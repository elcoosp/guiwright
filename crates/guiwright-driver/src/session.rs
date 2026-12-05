//! The session: adapter + tree service + event-driven wait loop + action
//! scheduler (architecture §5.1 "driver thread(s)" and §15.3 zero-polling).
//!
//! The session owns the adapter on one thread (the UI thread in embedded
//! mode). It pumps the adapter, feeds every resulting event (tree diffs,
//! presented frames) into the active waiter, and performs actions with
//! full actionability checking (§8.3). Checks run **exactly when the world
//! changes** — between frames the session does no CPU work.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use accesskit::NodeId;
use accesskit::Point;
use guiwright_core::actionability::{Check, CheckStatus, action_checks};
use guiwright_core::expect::DEFAULT_TIMEOUT;
use guiwright_core::tree::{Resolved, TreeService};
use guiwright_core::wait::{
    ChecksWaiter, CountMatch, CountWaiter, NotWaiter, StabilityTracker, WaitOutcome, Waiter,
    WaiterEvent,
};
use guiwright_core::{CoreError, NodeKey, Selector};
use guiwright_proto::schema::CheckedStateV1;
use guiwright_proto::shmring::{RingConfig, RingStats};

use crate::adapter::{
    ActionOutcome, AdapterError, FrameDeadline, FrameStamp, FrameworkAdapter, InputEvent, SemAction,
};
use crate::clock::{ClockReport, ClockService, LedgerCommand};
use crate::gesture::{Gesture, codegen_call, codegen_event_call, codegen_line, synthesize};
use crate::seams::SeamRegistry;
use guiwright_trace::schema::{KeyFact, PointerFact};
use guiwright_trace::video::{VideoOptions, VideoRecorder, VideoSummary};
use guiwright_trace::{AdapterRecord, TraceFile, TraceOptions, TraceRecorder};

/// Options for actions (§8.3 "Timeout & retries" + force mode).
#[derive(Clone, Debug)]
pub struct ActionOpts {
    pub timeout: Duration,
    /// Skip stability + hit-test checks (Playwright `force: true`).
    pub force: bool,
}

impl Default for ActionOpts {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
            force: false,
        }
    }
}

/// One evaluation of the pre-resolved actionability gate (M17): all
/// checks hold, or the node is still stuck on one of them.
enum GateEval {
    Pass,
    Pending { check: String, reason: String },
}

/// `AdapterError` → `CoreError` with the structure kept (M8): an
/// `AdapterError::Unsupported` maps to [`CoreError::Unsupported`], so the
/// GWP server answers `ErrorCode::Unsupported` instead of `Internal`.
fn adapter_error(err: AdapterError) -> CoreError {
    match err {
        AdapterError::Unsupported(what) => CoreError::Unsupported(what),
        AdapterError::Internal(msg) => CoreError::Other(msg),
    }
}

/// The wait-failure error (§8.3 "the error embeds the last tree
/// snapshot"): the check + reason carry the semantics, the tree summary
/// carries the state the waiter last saw. One formatter for both failure
/// sites in [`Session::wait_for`] (initial evaluation and the event loop)
/// so the wording cannot drift apart again.
fn wait_failure(
    selector: &Selector,
    failure: &guiwright_core::wait::WaitFailure,
    tree: &TreeService,
) -> CoreError {
    CoreError::Other(format!(
        "wait for `{}` failed: {} ({}) — {}",
        selector.render(),
        failure.check,
        failure.reason,
        tree.summary()
    ))
}

/// Facts for one live node (the codegen vocabulary, §13): role/name and
/// bounds exactly as the overlay badges and the inspector UIs print them.
fn node_facts(
    key: &NodeKey,
    node: &accesskit_consumer::NodeRef<'_>,
    tree: &TreeService,
) -> guiwright_inspect::codegen::NodeFacts {
    let bounds = node.bounding_box().map(|r| [r.x0, r.y0, r.x1, r.y1]);
    guiwright_inspect::codegen::NodeFacts {
        key: *key,
        role: Some(format!("{:?}", node.role())),
        name: node.label(),
        label: node.label(),
        value: node.value(),
        test_id: tree.test_id_of(key).map(str::to_string),
        bounds,
    }
}

/// One [`TreeDump`] row (§7 tree-dump domain, M11): the same facts the
/// overlay badges and codegen read, plus the child count the DFS order
/// pairs with.
fn snapshot_row(key: &NodeKey, node: &accesskit_consumer::NodeRef<'_>) -> SnapshotNode {
    SnapshotNode {
        key: *key,
        role: format!("{:?}", node.role()),
        name: node.label(),
        value: node.value(),
        bounds: node.bounding_box().map(|r| [r.x0, r.y0, r.x1, r.y1]),
        children: node.children().count() as u32,
    }
}

/// Result of a synthesized gesture (§9, M7) — the `GestureDone` reply's
/// payload in embedded form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GestureOutcome {
    /// The frame the batch was applied at (rendezvous, §15.4).
    pub applied_at_frame: u64,
    /// How many raw events the synthesis produced.
    pub events: usize,
    /// Human-readable summary (positions, key names, event count).
    pub detail: String,
}

/// A captured shot (§7 `Shot`, M10): the PNG bytes of one window frame or
/// element crop plus the frame they came from — the wire reply's payload
/// in embedded form. PNG is already DEFLATE-compressed, so the bytes ride
/// as-is (no LZ4 stage, §15.6; [`guiwright_proto::schema::MAX_FRAME_BYTES`]
/// bounds the size).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireShot {
    /// The session frame the pixels came from.
    pub frame_seq: u64,
    /// Pixel width of `png`.
    pub width: u32,
    /// Pixel height of `png`.
    pub height: u32,
    /// PNG-encoded RGBA8 (lossless, §10 "Output: PNG").
    pub png: Vec<u8>,
}

/// One row of a [`TreeDump`] (§7 tree-dump domain, M11): identity + the
/// facts the REPL/viewer render. Depth-first order + `children` rebuild
/// the hierarchy without parent pointers.
#[derive(Clone, Debug, PartialEq)]
pub struct SnapshotNode {
    pub key: NodeKey,
    /// AccessKit role `Debug` name (`Button`, …) — the wire selector
    /// vocabulary.
    pub role: String,
    pub name: Option<String>,
    pub value: Option<String>,
    /// Window-relative bounds, physical px.
    pub bounds: Option<[f64; 4]>,
    /// Immediate children (DFS order + this count rebuilds the tree).
    pub children: u32,
}

/// One node's identity facts (§7 describe domain, M36): the one-row read
/// beside [`TreeDump`]'s whole-tree walk — the same facts a
/// [`SnapshotNode`] carries, minus the walk (`children`). The wire reply
/// ([`guiwright_proto::schema::DescribedV1`]) mirrors it field for field;
/// the description fact (M64) rides the session row and the appended
/// [`guiwright_proto::schema::DescribedIdentityV1`] read — the M36 wire
/// encoding stays byte-pinned, the widening is its own domain.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeDescription {
    /// The described node — the handle the read was asked with.
    pub key: NodeKey,
    /// The node's current resolve generation (the handle was live here —
    /// the ABA guard the boundary enforced, §8.2 step 2).
    pub generation: u32,
    /// AccessKit role `Debug` name (`Button`, `TextInput`, …).
    pub role: String,
    /// Accessible name, when the node has one.
    pub name: Option<String>,
    /// Value (inputs), when the node carries one.
    pub value: Option<String>,
    /// Window-relative bounds, physical px (AccessKit convention).
    pub bounds: Option<[f64; 4]>,
    /// Accessible description, when the node carries one — the m38 read's
    /// fact (`description()` only, never the name or the value), the m64
    /// identity read's widening.
    pub description: Option<String>,
}

/// One node's state facts beside its identity row (§8.1, M68): the
/// [`NodeDescription`] row the [`Session::describe`] read answers plus
/// the state three — the m67 record's named standing gap, closed as a
/// composed row (the identity read's body stays untouched, the state
/// facts ride beside it). The wire reply
/// ([`guiwright_proto::schema::DescribedIdentityStateV1`]) flattens the
/// two (the m64 row-widening rule's third link).
#[derive(Clone, Debug, PartialEq)]
pub struct NodeStateDescription {
    /// The identity row the state facts answer (the M36/M64 facts).
    pub row: NodeDescription,
    /// The focused fact: the node IS the tree's focus right now (the
    /// core `Check::Focused` read's shape, [`TreeService::focus`]
    /// equality).
    pub focused: bool,
    /// The enabled fact: false = the AccessKit `Disabled` state flag set
    /// (the core `Check::Enabled` / `Check::Disabled` read's shape).
    pub enabled: bool,
    /// The checked tri-state beside the not-checkable fact — the
    /// [`guiwright_proto::schema::CheckedStateV1`] vocabulary word,
    /// never an `Option<bool>` (a mixed checkbox is not an unchecked
    /// one).
    pub checked: CheckedStateV1,
}

/// The describe-all editable read's row (m28's deferred half — the
/// effective read-only fact at set width): the
/// [`NodeStateDescription`] facts plus the effective editable fact the
/// kit's `to_be_editable` / `to_be_readonly` rows read. The wire reply
/// ([`guiwright_proto::schema::DescribedEditableV1`]) flattens the two
/// (the m64 row-widening rule's next link).
#[derive(Clone, Debug, PartialEq)]
pub struct NodeEditableDescription {
    /// The identity-state row the effective fact rides beside (the
    /// M36/M64/M68 facts).
    pub state: NodeStateDescription,
    /// The effective editable fact (M28's read over the door): true
    /// while the node reads editable — the AccessKit `read_only` flag
    /// plus the consumer's role rules
    /// (`should_have_read_only_state_by_default` and the read-only-
    /// supported set), the core `Check::Editable` check's one boolean.
    pub editable: bool,
}

/// The full-tree dump (§7 tree-dump domain, M11): the whole logical tree
/// as data, depth-first per window root (§16 v0.4 — disjoint subtrees, one
/// walk per window target).
#[derive(Clone, Debug, PartialEq)]
pub struct TreeDump {
    /// The tree generation the dump was taken at.
    pub tree_seq: u64,
    /// Dumped node count (== `nodes.len()`).
    pub node_count: usize,
    /// The focused node, when the tree has one.
    pub focus: Option<NodeKey>,
    /// Depth-first per window root, roots in adapter-reported window
    /// order.
    pub nodes: Vec<SnapshotNode>,
}

/// Encode a captured frame through one codec, optionally cropping it
/// first (the §10 element path). Shared by [`Session::screenshot_window`]
/// and [`Session::screenshot_element`]; errors keep the capture context.
fn encode_frame(
    frame: &crate::adapter::FrameRef,
    crop: Option<(u32, u32, u32, u32)>,
    codec: guiwright_shot::codec::FrameCodec,
) -> Result<Vec<u8>, CoreError> {
    let pixels = frame.pixels.as_ref().ok_or(CoreError::Unsupported(
        "screenshot (adapter returned a frame without pixels, §6.2)",
    ))?;
    let image = guiwright_shot::Image {
        width: frame.size.0,
        height: frame.size.1,
        rgba: pixels.to_vec(),
    };
    let cropped = match crop {
        Some((x0, y0, x1, y1)) => guiwright_shot::crop(&image, x0, y0, x1, y1)
            .map_err(|e| CoreError::other(format!("element crop failed (§10): {e}")))?,
        None => image,
    };
    codec
        .encode(&cropped)
        .map_err(|e| CoreError::other(format!("shot {codec:?} encode failed: {e}")))
}

/// PNG-encode a captured frame, optionally cropping it first (the §10
/// screenshot paths stay PNG: baselines are renderer-suffixed `.png`
/// baselines, the §10 bless/diff flow rides them).
fn encode_frame_png(
    frame: &crate::adapter::FrameRef,
    crop: Option<(u32, u32, u32, u32)>,
) -> Result<Vec<u8>, CoreError> {
    encode_frame(frame, crop, guiwright_shot::codec::FrameCodec::Png)
}

/// Fold a diff summary's node keys to the recorder's node-id rows
/// (`trees/diff.bin`, §12) — the AccessKit `NodeId` the session keys
/// carry, losslessly for the adapter-minted logical handles too
/// (`node_id`'s normalization).
fn diff_ids(keys: &[NodeKey]) -> Vec<u64> {
    keys.iter().map(|key| node_id(key).0).collect()
}

/// The §12 ghost-replay facts of one input event — the structured data
/// half (`PointerFact`/`KeyFact`) plus the row's human detail string. The
/// viewer's input replay reads the facts, never the prose.
fn input_facts(ev: &InputEvent) -> (Option<PointerFact>, Option<KeyFact>, String) {
    match ev {
        InputEvent::PointerDown { x, y, .. } => (
            Some(PointerFact {
                x: *x,
                y: *y,
                pressed: true,
            }),
            None,
            format!("pointer down ({x}, {y})"),
        ),
        InputEvent::PointerUp { x, y, .. } => (
            Some(PointerFact {
                x: *x,
                y: *y,
                pressed: false,
            }),
            None,
            format!("pointer up ({x}, {y})"),
        ),
        InputEvent::PointerMove { x, y } => (
            Some(PointerFact {
                x: *x,
                y: *y,
                pressed: false,
            }),
            None,
            format!("pointer move ({x}, {y})"),
        ),
        InputEvent::Wheel { dx, dy } => (None, None, format!("wheel ({dx}, {dy})")),
        InputEvent::KeyDown { key, .. } => (
            None,
            Some(KeyFact { key: key.clone() }),
            format!("key down {key}"),
        ),
        InputEvent::KeyUp { key, .. } => (
            None,
            Some(KeyFact { key: key.clone() }),
            format!("key up {key}"),
        ),
        InputEvent::TextInput { text } => (
            None,
            Some(KeyFact { key: text.clone() }),
            format!("text {text}"),
        ),
    }
}

/// The `GestureDone` detail line: positions and event count, matching the
/// golden-vector wording ("clicked at (12.5, 30) — 3 events").
fn gesture_detail(gesture: &Gesture, events: usize) -> String {
    let n = if events == 1 {
        "1 event".to_string()
    } else {
        format!("{events} events")
    };
    match gesture {
        Gesture::Click { x, y, count: 1, .. } => format!("clicked at ({x}, {y}) — {n}"),
        Gesture::Click { x, y, count: 2, .. } => format!("double-clicked at ({x}, {y}) — {n}"),
        Gesture::Click { x, y, count, .. } => {
            format!("clicked ×{count} at ({x}, {y}) — {n}")
        }
        Gesture::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
            ..
        } => format!("dragged ({from_x}, {from_y}) → ({to_x}, {to_y}) — {n}"),
        Gesture::Wheel { dx, dy } => format!("wheeled ({dx}, {dy}) — {n}"),
        Gesture::Key { key, modifiers } if modifiers.is_empty() => {
            format!("pressed {key} — {n}")
        }
        Gesture::Key { key, modifiers } => {
            format!("pressed {}+{key} — {n}", modifiers.join("+"))
        }
        Gesture::Type { text } => format!("typed {} chars — {n}", text.chars().count()),
    }
}

/// What one pump produced (for traces and tests).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PumpSummary {
    pub frames_presented: usize,
    pub tree_changed: bool,
    pub quiescent: bool,
}

/// The outcome of a completed wait: either a resolved node or
/// satisfied-by-absence (only possible for pure-negation assertions).
#[derive(Clone, Debug)]
pub enum WaitResolved {
    Node(Resolved),
    /// `expect(...).to_be_hidden()` on a node that never existed
    /// (Playwright parity). No node to act on.
    Absent,
}

impl WaitResolved {
    /// Unwrap for action paths — absence is an error there.
    pub fn into_node(self) -> Result<Resolved, CoreError> {
        match self {
            WaitResolved::Node(r) => Ok(r),
            WaitResolved::Absent => Err(CoreError::Other(
                "action target vanished before the action could run".into(),
            )),
        }
    }
}

/// Session state machine around an adapter (§5.1).
pub struct Session<A: FrameworkAdapter> {
    adapter: A,
    tree: TreeService,
    tree_seq: u64,
    frame_seq: u64,
    /// The most recent presented frame stamp (§7, M12): the seq + hash
    /// the event channel's `FramePresented` carries.
    last_presented: Option<FrameStamp>,
    /// Virtual clock service (§14): stepping plans + `clock.bin` ledger.
    clock_service: ClockService,
    /// App-registered state seams (§14 mock domain); executed via
    /// `adapter.run_in` inside the runner context.
    seams: SeamRegistry,
    /// Mock-domain overrides: seam id → canned response (`None` = run the
    /// real hook). Registered via GWP `Mock::InstallSeam`.
    seam_overrides: BTreeMap<String, Option<String>>,
    /// The seam `reset_state(scope)` runs (§14 fixture parity).
    reset_seam: String,
    /// Video recording service (§10, M3): present-frame capture riding
    /// the pump loop. `None` = not recording.
    video: Option<VideoRecorder>,
    /// Trace archive recorder (§12, M97): the session-side `gwtrace/v1`
    /// writer the wire Trace domain's Start/Stop arms control — the same
    /// recorder the kit's embedded `enable_trace` path starts, fed from
    /// the session's own taps (tree diffs, presented frames, protocol
    /// calls, the clock ledger). `None` = not recording.
    trace: Option<TraceRecorder>,
    /// The §12 `logs.ndjson` tee's subscriber scope: the thread-local
    /// `tracing` default that routes the session thread's records into
    /// the recording archive, installed at start and dropped at stop
    /// (the guard restores the previous default — the live tail's layer
    /// when the M14 knob is on, nothing otherwise). `None` = not recording.
    trace_log_guard: Option<tracing::subscriber::DefaultGuard>,
    /// The session thread's log tap (the M14 producer end), held so the
    /// tee's subscriber can rebuild the tail's layer beside its own while
    /// an archive records — the live `EventV1::Log` flow keeps flowing.
    /// `None` = the session spawned without the tail.
    log_tap: Option<crate::log_tail::LogTap>,
    /// The window scope the recording was started under (the m6 §5/m7 §4
    /// deferred half — "window-tagged streams ride the same handle
    /// vocabulary"): the scope root the presented frames crop to.
    /// `None` = the whole-session whole-frame shape (the pre-scope
    /// byte-compat behavior, and `main`, which is the whole tree).
    video_scope: Option<NodeKey>,
    /// The §15.6 shared-frame ring publisher: every presented frame is
    /// offered to the ring so a same-host client reads pixels outside the
    /// door. `None` = not publishing (the default).
    frame_ring: Option<crate::frame_ring::FrameRingPublisher>,
    /// Remote codegen recorder (§13, M4): active while a GWP client has
    /// issued `Inspect::StartRecording`. Embedded sessions never touch it
    /// — the kit records through its own locator taps (`App::codegen`).
    codegen: Option<guiwright_inspect::codegen::CodegenRecorder>,
    /// Inspector overlay session (§13, M8): `true` while a client asked
    /// for the overlay (`Inspect::EnableOverlay` or the first
    /// `Highlight`). While active, every pump rebuilds the plan from the
    /// current tree indexes and hands it to the adapter — badges are
    /// never stale. The adapter composites it at present time.
    overlay_active: bool,
    /// The node the hover outline aims at (`Inspect::Highlight`), if any.
    highlight: Option<NodeKey>,
    /// Default action timeout (P1.6): the `[timeouts] action` config value,
    /// applied to actions that do not carry an explicit [`ActionOpts`].
    /// Defaults to [`DEFAULT_TIMEOUT`]; the kit sets it from `Guiwright.toml`.
    action_timeout: Duration,
}

impl<A: FrameworkAdapter> Session<A> {
    pub fn new(adapter: A) -> Self {
        Self {
            adapter,
            tree: TreeService::new(),
            tree_seq: 0,
            frame_seq: 0,
            last_presented: None,
            clock_service: ClockService::new(),
            seams: SeamRegistry::new(),
            seam_overrides: BTreeMap::new(),
            reset_seam: "reset_state".into(),
            video: None,
            video_scope: None,
            trace: None,
            trace_log_guard: None,
            log_tap: None,
            frame_ring: None,
            action_timeout: DEFAULT_TIMEOUT,
            codegen: None,
            overlay_active: false,
            highlight: None,
        }
    }

    pub fn tree(&self) -> &TreeService {
        &self.tree
    }

    /// Set the default action timeout (P1.6 — the `[timeouts] action` config
    /// value). Actions without an explicit [`ActionOpts`] use it.
    pub fn set_action_timeout(&mut self, timeout: Duration) {
        self.action_timeout = timeout;
    }

    /// The default action timeout (P1.6).
    pub fn action_timeout(&self) -> Duration {
        self.action_timeout
    }

    /// Adopt the session thread's log tap (the M14 producer end) — the
    /// server hands its tap over at boot so the §12 tee's subscriber can
    /// rebuild the tail's layer beside its own while an archive records.
    pub(crate) fn set_log_tap(&mut self, tap: crate::log_tail::LogTap) {
        self.log_tap = Some(tap);
    }

    /// The most recent presented frame stamp (§7, M12): the seq + hash
    /// the event channel's `FramePresented` carries. `None` until the
    /// adapter presents its first frame.
    pub fn last_presented(&self) -> Option<FrameStamp> {
        self.last_presented
    }

    pub fn adapter(&self) -> &A {
        &self.adapter
    }

    pub fn adapter_mut(&mut self) -> &mut A {
        &mut self.adapter
    }

    /// Pump the adapter once and integrate the outcome: tree diffs feed the
    /// tree service, frame stamps feed stability bookkeeping. This is the
    /// frame-boundary rendezvous (§15.4): **one rendezvous per action**,
    /// no "spin the loop N times" heuristics.
    pub fn pump(&mut self) -> PumpSummary {
        // Pump the framework loop with a short frame deadline; the session
        // re-checks outer deadlines between pumps.
        let outcome = self
            .adapter
            .pump(FrameDeadline::within(Duration::from_millis(30)));
        let mut summary = PumpSummary::default();

        if let Some(update) = self.adapter.tree_update() {
            let diff = self.tree.apply_update(update);
            self.tree_seq += 1;
            summary.tree_changed = true;
            self.trace_diff(self.frame_seq, &diff);
        }
        if let Some(diff) = self.adapter.logical_snapshot() {
            // Level-2 adapters synthesize an AccessKit-shaped update
            // (§6.1): selectors, actionability and expect run unchanged on
            // the consumer tree; actions come back with the adapter-minted
            // NodeIds (session.rs `node_id`).
            let diff_summary = self.tree.apply_update(diff.update);
            for (node, test_id) in diff.test_ids {
                self.tree.register_test_id(
                    guiwright_core::NodeKey::AccessKit {
                        tree: accesskit::TreeId::ROOT,
                        node: NodeId(node),
                    },
                    test_id,
                );
            }
            self.tree_seq += 1;
            summary.tree_changed = true;
            self.trace_diff(self.frame_seq, &diff_summary);
        }

        for stamp in &outcome.frames {
            self.frame_seq = self.frame_seq.max(stamp.seq);
            self.last_presented = Some(*stamp);
            let _info = self.tree.frame_presented(stamp.hash);
            summary.frames_presented += 1;
        }

        // Trace archive frame feed (§12, M97): presented frames land as
        // the archive's hash-deduped `frames/<seq>.png` set — the same
        // whole-frame readback the video capture rides, gated on the
        // adapter's §6.2 pixel row. A pixel-less adapter records the
        // session honestly (`frames: 0` in the reply stats, no rows in
        // the archive) — never a guessed raster. The recorder dedups by
        // the stamp's own digest (§10's hash discipline at archive
        // width), so a static span compresses to the first frame.
        if self.trace.is_some() {
            let caps = self.adapter.meta().caps;
            if caps.last_frame || caps.render_frame {
                // The archive's codec routes the encode (§10): png by
                // default, webp-lossless when the options name it — the
                // recorder's tag is the single source of truth.
                let codec = self
                    .trace
                    .as_ref()
                    .map(guiwright_trace::TraceRecorder::frame_codec);
                for stamp in &outcome.frames {
                    let frame = self.adapter.last_frame();
                    let encoded = codec
                        .zip(frame.as_ref())
                        .and_then(|(c, f)| encode_frame(f, None, c).ok());
                    if let (Some(rec), Some(encoded)) = (self.trace.as_mut(), encoded) {
                        rec.frame(stamp.seq, stamp.hash, encoded);
                    }
                }
            }
        }

        // Video capture (§10, M3): every presented frame is offered to the
        // recorder — hash-equality dedup drops static spans, the ring is
        // bounded, and encoding happens on the writer thread (§15.4: the
        // UI thread only hands over an `Arc` clone). A window-scoped
        // recording (m6 §5/m7 §4) crops each frame to the window subtree's
        // bounds first: the stream is that window's, the adapter's
        // whole-frame stamp digest cannot vouch for a sub-rect, so the
        // dedup digest is the crop's own (§10's strided-sample rule applied
        // to the crop), and a scope with no bounds answers the counted
        // skip — never a guessed rect.
        if self.video.is_some() {
            for stamp in &outcome.frames {
                let frame = self.adapter.last_frame();
                if let (Some(rec), Some(frame)) = (self.video.as_mut(), frame) {
                    match (&self.video_scope, &self.tree) {
                        (Some(root), tree) => match tree.subtree_bounds(root) {
                            Some(rect) => {
                                if let Some((width, height, cropped, digest)) =
                                    crop_to_rect(&frame, rect)
                                {
                                    rec.push_frame(
                                        stamp.seq,
                                        digest,
                                        width,
                                        height,
                                        Some(&cropped),
                                    );
                                } else {
                                    // Empty/degenerate crop: a counted skip,
                                    // the honest shape the recorder already
                                    // speaks for pixel-less frames.
                                    rec.push_frame(stamp.seq, stamp.hash, 0, 0, None);
                                }
                            }
                            None => {
                                rec.push_frame(stamp.seq, stamp.hash, 0, 0, None);
                            }
                        },
                        (None, _) => {
                            rec.push_frame(
                                stamp.seq,
                                stamp.hash,
                                frame.size.0,
                                frame.size.1,
                                frame.pixels.as_ref(),
                            );
                        }
                    }
                }
            }
        }

        // The §15.6 shared-frame ring: every presented frame is offered to
        // the publisher (the same last_frame tap the video recorder uses),
        // so a same-host client reads pixels outside the door. Declines
        // and ring errors never disturb the session (the publisher counts
        // and logs them).
        if let Some(ring) = self.frame_ring.as_mut() {
            for stamp in &outcome.frames {
                let frame = self.adapter.last_frame();
                ring.offer(stamp.seq, frame.as_ref());
            }
        }

        summary.quiescent = outcome.is_quiescent();

        // Inspector overlay refresh (§13, M8): while a session runs, the
        // plan tracks the tree every pump — the adapter composites the
        // fresh plan in its next pass. Opt-in cost: sessions without the
        // overlay never build a plan (zero-polling discipline, §15.3).
        if self.overlay_active {
            let plan = self.build_overlay_plan();
            if let Err(err) = self.adapter.show_overlay(Some(&plan)) {
                tracing::debug!(%err, "inspect overlay refresh failed; keeping the last plan");
            }
        }
        summary
    }

    // --- Video service (§10, M3) ------------------------------------------

    /// Start recording presented frames into `dir` (§10). Requires the
    /// adapter's §6.2 pixel capability row (`last_frame` or
    /// `render_frame`); refuses when a recording is already running.
    /// `fps = 0` selects the driver default (25).
    pub fn video_start_in(&mut self, dir: &Path, fps: u32) -> Result<(), CoreError> {
        self.video_start_scoped(dir, fps, None)
    }

    /// Start recording **one window's stream** (the m6 §5/m7 §4 deferred
    /// half — "the trace/video services record the session;
    /// window-tagged streams ride the same handle vocabulary in a
    /// follow-up"): the handle is validated against the tree's live
    /// targets before the recorder exists (an unknown handle is the typed
    /// [`CoreError::UnknownWindow`], never a mid-stream failure), and
    /// every presented frame is cropped to that window's subtree bounds
    /// (§10's element-crop rule at window width — the same
    /// clip-by-resolved-rect contract, re-resolved per frame so a moving
    /// or resizing window stays honest). A frame whose scope carries no
    /// bounds is a counted skip. `main` is the whole tree: the recording
    /// keeps the byte-compat whole-frame shape.
    pub fn video_start_in_window(
        &mut self,
        dir: &Path,
        fps: u32,
        window: &str,
    ) -> Result<(), CoreError> {
        self.video_start_scoped(dir, fps, Some(window))
    }

    /// The shared start (the wire's ride and the kit's scoped handle both
    /// land here): `window = Some(handle)` validates the handle against the
    /// tree's live targets and pins the scope root the pump's capture loop
    /// crops to — an empty handle is the unscoped whole-frame shape — while
    /// `None` records the session whole-frame (the byte-compat default).
    pub fn video_start_scoped(
        &mut self,
        dir: &Path,
        fps: u32,
        window: Option<&str>,
    ) -> Result<(), CoreError> {
        let caps = self.adapter.meta().caps;
        if !caps.last_frame && !caps.render_frame {
            return Err(CoreError::Unsupported(
                "video (adapter exposes no pixel path, §6.2)",
            ));
        }
        if self.video.is_some() {
            return Err(CoreError::Other(
                "a video recording is already running".into(),
            ));
        }
        let scope = match window {
            None | Some("") => None,
            Some(handle) => {
                // The tree is the source of truth (§16 v0.4): validation
                // happens here, at start — `main` answers the whole tree
                // (no crop), a grafted handle answers its subtree root.
                self.window_scope(handle)?
            }
        };
        let path = dir.join(format!(
            "guiwright-video-{}-{}.webm",
            std::process::id(),
            guiwright_trace::video::epoch_ms()
        ));
        let recorder = VideoRecorder::start(path, &VideoOptions::new(fps))
            .map_err(|e| CoreError::Other(format!("video start: {e}")))?;
        self.video = Some(recorder);
        self.video_scope = scope;
        Ok(())
    }

    /// Start recording into the default directory (`GUIWRIGHT_VIDEO_DIR`
    /// or the OS temp dir) — the remote-mode default, since the client
    /// learns the finalized path from the `VideoFile` reply (§7).
    pub fn video_start(&mut self, fps: u32) -> Result<(), CoreError> {
        let dir = Self::default_video_dir();
        self.video_start_in(&dir, fps)
    }

    /// Start recording **one window's stream** into the default directory:
    /// the kit's `app.window(h).video().start(fps)` surface — the same
    /// scope contract [`Self::video_start_in_window`] pins, with the
    /// remote-mode default dir.
    pub fn video_start_window(&mut self, fps: u32, window: &str) -> Result<(), CoreError> {
        let dir = Self::default_video_dir();
        self.video_start_in_window(&dir, fps, window)
    }

    /// The artifact dir for default-dir starts (`GUIWRIGHT_VIDEO_DIR` or
    /// the OS temp dir).
    fn default_video_dir() -> PathBuf {
        std::env::var_os("GUIWRIGHT_VIDEO_DIR").map_or_else(std::env::temp_dir, PathBuf::from)
    }

    /// Stop and finalize the recording; one final pump lands the last
    /// requested frame before the encoder closes (§15.4). Idempotence via
    /// error: stopping twice is an error, mirroring `Clock` domain rules.
    pub fn video_stop(&mut self) -> Result<VideoSummary, CoreError> {
        if self.video.is_none() {
            return Err(CoreError::Other("no video recording is running".into()));
        }
        self.pump();
        let recorder = self.video.take().expect("checked above");
        self.video_scope = None;
        recorder
            .stop()
            .map_err(|e| CoreError::Other(format!("video stop: {e}")))
    }

    // --- Trace service (§12, M97) ------------------------------------------

    /// Start recording the session into a `gwtrace/v1` archive (§12)
    /// under `dir`. The archive carries the session-side taps: the tree
    /// diffs and presented frames the pump integrates, the protocol calls
    /// the server dispatch records, and the virtual-clock ledger folded
    /// at stop (`clock.bin`, §14 "clock.bin in traces replays timing").
    /// `window` tags the stream with one window target (the m6 §5 handle
    /// vocabulary the video scope rides). Refuses when an archive is
    /// already recording (single-slot, the video rule).
    pub fn trace_start_in(
        &mut self,
        dir: &Path,
        test: &str,
        window: Option<&str>,
    ) -> Result<(), CoreError> {
        if self.trace.is_some() {
            return Err(CoreError::Other(
                "a trace recording is already running".into(),
            ));
        }
        let meta = self.adapter.meta();
        let mut options = TraceOptions::new(
            dir.join(format!(
                "guiwright-trace-{}-{}.zip",
                std::process::id(),
                guiwright_trace::video::epoch_ms()
            )),
            test,
            AdapterRecord {
                name: meta.name.to_string(),
                framework: meta.framework.to_string(),
                framework_version: meta.framework_version.clone(),
            },
        );
        if let Some(handle) = window {
            options = options.with_window(handle);
        }
        // The §10 codec knob rides the environment the dir knob rides:
        // `GUIWRIGHT_TRACE_CODEC=webp` records the frame set lossless-webp
        // (`meta.frame_codec` tags it); the default stays png.
        options = options.with_frame_codec(guiwright_shot::codec::FrameCodec::from_env());
        // The §12 `logs.ndjson` tee: while the archive records, the
        // session thread's `tracing` records land in it — the layer
        // `guiwright-trace` has shipped since the first archive cut, now
        // installed by the surface that owns the recorder. The scope is
        // the recording: a thread-local default swapped for the guard's
        // lifetime, restored at stop. The M14 tail's layer rides beside
        // it when the tap exists, so the live `EventV1::Log` flow keeps
        // flowing while the tee captures.
        use tracing_subscriber::layer::SubscriberExt as _;
        let (recorder, sink) = TraceRecorder::start_with_sink(options);
        let layer = guiwright_trace::TraceLogLayer::new(sink);
        self.trace_log_guard = Some(match &self.log_tap {
            Some(tap) => tracing::subscriber::set_default(
                tracing_subscriber::registry()
                    .with(crate::log_tail::LogTapLayer::new(tap))
                    .with(layer),
            ),
            None => tracing::subscriber::set_default(tracing_subscriber::registry().with(layer)),
        });
        self.trace = Some(recorder);
        Ok(())
    }

    /// Start recording into the default directory (`GUIWRIGHT_TRACE_DIR`
    /// or the OS temp dir) — the remote-mode default, since the client
    /// learns the finalized archive from the `TraceFile` reply (§7).
    pub fn trace_start(&mut self, test: &str) -> Result<(), CoreError> {
        let dir = Self::default_trace_dir();
        self.trace_start_in(&dir, test, None)
    }

    /// The artifact dir for default-dir starts (`GUIWRIGHT_TRACE_DIR` or
    /// the OS temp dir).
    fn default_trace_dir() -> PathBuf {
        std::env::var_os("GUIWRIGHT_TRACE_DIR").map_or_else(std::env::temp_dir, PathBuf::from)
    }

    /// Record one protocol call (§12 `events.ndjson`: "input events,
    /// semantic actions and protocol calls") — the server dispatch's tap.
    /// No-op unless an archive is recording.
    pub fn trace_protocol(&mut self, kind: &'static str) {
        let frame = self.frame_seq();
        if let Some(rec) = self.trace.as_mut() {
            rec.event(frame, "protocol", kind);
        }
    }

    /// Feed one applied tree diff into the archive (`trees/diff.bin`,
    /// §12) — the pump's `TreeDiffSummary` folded to the recorder's
    /// node-id rows. No-op unless an archive is recording.
    fn trace_diff(&mut self, frame_seq: u64, diff: &guiwright_core::TreeDiffSummary) {
        let Some(rec) = self.trace.as_mut() else {
            return;
        };
        rec.tree_diff(
            frame_seq,
            diff_ids(&diff.added),
            diff_ids(&diff.updated),
            diff_ids(&diff.removed),
            diff.focus_changed,
        );
    }

    /// Stop and finalize the archive; one final pump lands the last
    /// frame's feed before the zip closes (§15.4, the video stop rule).
    /// The virtual-clock ledger folds into `clock.bin` here — the archive
    /// is finalized at stop, so the whole ledger lands once. Idempotence
    /// via error: stopping twice is an error, mirroring the video rules.
    pub fn trace_stop(&mut self) -> Result<TraceFile, CoreError> {
        if self.trace.is_none() {
            return Err(CoreError::Other("no trace recording is running".into()));
        }
        self.pump();
        let mut recorder = self.trace.take().expect("checked above");
        // The tee's scope ends with the recording: drop the guard so the
        // thread's previous default (the live tail's layer, or none)
        // returns before the archive finalizes — a second archive re-tees
        // from empty, never stacked layers.
        drop(self.trace_log_guard.take());
        let ledger = self.clock_ledger();
        let mut previous_us: Option<u64> = None;
        for entry in ledger {
            let command = match entry.command {
                crate::clock::LedgerCommand::InstallVirtual => {
                    guiwright_trace::ClockCommand::InstallVirtual
                }
                crate::clock::LedgerCommand::FastForward => {
                    let delta = entry
                        .virtual_time_us
                        .saturating_sub(previous_us.unwrap_or(0));
                    guiwright_trace::ClockCommand::FastForward { micros: delta }
                }
                crate::clock::LedgerCommand::RunFor => {
                    guiwright_trace::ClockCommand::RunFor { micros: 0 }
                }
                crate::clock::LedgerCommand::Pause => guiwright_trace::ClockCommand::Pause,
                crate::clock::LedgerCommand::Resume => guiwright_trace::ClockCommand::Resume,
                crate::clock::LedgerCommand::SetTime => {
                    guiwright_trace::ClockCommand::FastForward {
                        micros: entry
                            .virtual_time_us
                            .saturating_sub(previous_us.unwrap_or(0)),
                    }
                }
            };
            recorder.clock_jump(guiwright_trace::ClockJump {
                frame_seq: entry.frame_seq,
                command,
                virtual_time_us: entry.virtual_time_us,
            });
            previous_us = Some(entry.virtual_time_us);
        }
        recorder
            .stop()
            .map_err(|e| CoreError::Other(format!("trace stop: {e}")))
    }

    /// Is a recording currently running?
    pub fn recording(&self) -> bool {
        self.video.is_some()
    }

    // --- Shared-frame ring (§15.6) ------------------------------------------

    /// Start publishing presented frames into the §15.6 shared-frame ring
    /// at `path` (the same `last_frame` tap the video recorder rides).
    /// The ring materializes on the first publishable frame — its declared
    /// geometry is that frame's dimensions. Requires no capability row:
    /// pixel-less sessions publish nothing (the skip counter stays
    /// honest).
    ///
    /// # Errors
    /// [`CoreError::Other`] when a ring is already publishing (the SPSC
    /// contract is single-writer).
    pub fn frame_ring_start(&mut self, path: &Path) -> Result<(), CoreError> {
        self.frame_ring_start_with(path, RingConfig::new())
    }

    /// [`Session::frame_ring_start`] with an explicit slot budget; the
    /// slot size still follows the first frame's geometry.
    ///
    /// # Errors
    /// As [`Session::frame_ring_start`].
    pub fn frame_ring_start_with(
        &mut self,
        path: &Path,
        config: RingConfig,
    ) -> Result<(), CoreError> {
        if self.frame_ring.is_some() {
            return Err(CoreError::Other(
                "a frame ring is already publishing".into(),
            ));
        }
        self.frame_ring = Some(crate::frame_ring::FrameRingPublisher::with_config(
            path.to_path_buf(),
            config,
        ));
        Ok(())
    }

    /// Stop publishing and report the ring's counters. The committed
    /// frames stay readable — the reader holds the inode open.
    ///
    /// # Errors
    /// [`CoreError::Other`] when no ring is publishing (idempotence via
    /// error, mirroring [`Session::video_stop`]).
    pub fn frame_ring_stop(&mut self) -> Result<RingStats, CoreError> {
        let publisher = self
            .frame_ring
            .take()
            .ok_or(CoreError::Other("no frame ring is publishing".into()))?;
        Ok(publisher.stats())
    }

    /// The publishing ring's counters, `None` when not publishing.
    pub fn frame_ring_stats(&self) -> Option<RingStats> {
        self.frame_ring
            .as_ref()
            .map(crate::frame_ring::FrameRingPublisher::stats)
    }

    // --- Screenshots (§7 render domain, §10 capture) ----------------------

    /// Render the window frame once and PNG-encode it (§7 `Screenshot::
    /// Window` → `Shot`). The §10 capture path: `render_frame` (the
    /// headless on-demand hook — the same path the kit's window-level
    /// `App::screenshot` uses), no re-render beyond that one pass.
    ///
    /// Adapters without a pixel path report `Unsupported` (§6.2) — the
    /// capability row is the contract, so remote clients get the same
    /// honest error the embedded surface gives.
    pub fn screenshot_window(&mut self) -> Result<WireShot, CoreError> {
        self.pump();
        let frame = self.render_once()?;
        let png = encode_frame_png(&frame, None)?;
        Ok(WireShot {
            frame_seq: self.frame_seq,
            width: frame.size.0,
            height: frame.size.1,
            png,
        })
    }

    /// Crop one resolved node's bounds out of a single window frame
    /// (§7 `Screenshot::Element` → `Shot`; §10 "crop from the window frame
    /// by the node's clip-aware rect — never re-render"). Resolution (and
    /// its auto-wait) is the caller's job — the GWP server resolves with
    /// the request's `timeout_ms` exactly like the `Resolve` arm, embedded
    /// callers resolve through [`Session::resolve`].
    ///
    /// A node without bounds (windows/containers the framework lays out
    /// virtually) is an honest error, not an empty crop (the M9 wording).
    pub fn screenshot_element(&mut self, key: &NodeKey) -> Result<WireShot, CoreError> {
        self.pump();
        let node = self
            .tree
            .node(key)
            .ok_or(CoreError::UnknownNode { key: *key })?;
        let rect = node.bounding_box().ok_or_else(|| {
            CoreError::other(format!("{key:?} has no bounds — nothing to crop (§10)"))
        })?;
        let frame = self.render_once()?;
        // Physical px → the crop window, clamped into the frame (the same
        // guarded conversion the kit's locator screenshot runs: the clamp
        // pins the value into `[0, max]` before the conversion, and the
        // `u32::try_from` proves the range instead of truncating —
        // `unwrap_or(max)` is the unreachable arm, kept honest by the
        // clamp).
        let clamp = |v: f64, max: u32| {
            u32::try_from(v.round().clamp(0.0, f64::from(max)) as i64).unwrap_or(max)
        };
        let x0 = clamp(rect.x0, frame.size.0);
        let y0 = clamp(rect.y0, frame.size.1);
        let x1 = clamp(rect.x1, frame.size.0);
        let y1 = clamp(rect.y1, frame.size.1);
        let png = encode_frame_png(&frame, Some((x0, y0, x1, y1)))?;
        Ok(WireShot {
            frame_seq: self.frame_seq,
            width: x1.saturating_sub(x0),
            height: y1.saturating_sub(y0),
            png,
        })
    }

    /// The one §10 render pass both screenshot paths share. A pump first:
    /// freshly-queued diffs are visible and the frame stamp is current
    /// (the same consistency rule `resolve` follows).
    fn render_once(&mut self) -> Result<crate::adapter::FrameRef, CoreError> {
        let frame = self.adapter.render_frame(None).map_err(adapter_error)?;
        if frame.pixels.is_none() {
            return Err(CoreError::Unsupported(
                "screenshot (adapter returned a frame without pixels, §6.2)",
            ));
        }
        Ok(frame)
    }

    // --- Tree dump (§7 tree domain, M11) ----------------------------------

    /// Read the whole logical tree as data (§7 `Snapshot::Full` →
    /// `TreeDump`): the CDP "DOM snapshot" analog — the M0-era promise the
    /// summary-only `TreeSnapshot` carried ("full snapshot rides the wire
    /// once traces land"; traces shipped in M1, this is the dump).
    ///
    /// The walk is depth-first per window root (§16 v0.4): every window's
    /// subtree appears exactly once, roots in adapter-reported window
    /// order, so `children` counts rebuild the hierarchy. Session-wide by
    /// design — the connection's resolve scope narrows locators, not
    /// whole-tree reads.
    pub fn tree_dump(&mut self) -> TreeDump {
        self.pump();
        let focus = self.tree.focus();
        let mut nodes = Vec::new();
        for window in self.tree.windows() {
            let Some(root) = self.tree.node(&window.root) else {
                continue;
            };
            nodes.push(snapshot_row(&window.root, &root));
            self.tree.descendants(&window.root, &mut |key, node| {
                nodes.push(snapshot_row(&key, node));
            });
        }
        let node_count = nodes.len();
        TreeDump {
            tree_seq: self.tree_seq,
            node_count,
            focus,
            nodes,
        }
    }

    /// Read one subtree as data (§7 `Snapshot::Filtered` → `TreeDump`,
    /// M13): the depth-first walk rooted at `root` — the same row shape
    /// and ordering rules as [`Session::tree_dump`], restricted to the
    /// resolved node's descendants (the row for the root itself comes
    /// first, mirroring the per-window walks). The focus rides along only
    /// when it lives inside the dumped subtree; a node outside it is not
    /// this dump's fact to report.
    ///
    /// Consistency is the caller's job exactly like the `Full` form: the
    /// GWP server resolves (and thereby pumps) first, so the dump
    /// describes the tree as it is *now*.
    pub fn tree_dump_under(&mut self, root: &NodeKey) -> Result<TreeDump, CoreError> {
        let node = self
            .tree
            .node(root)
            .ok_or(CoreError::UnknownNode { key: *root })?;
        let focus = self.tree.focus();
        let mut nodes = vec![snapshot_row(root, &node)];
        self.tree
            .descendants(root, &mut |key, node| nodes.push(snapshot_row(&key, node)));
        let node_count = nodes.len();
        let focus = focus.filter(|focused| nodes.iter().any(|row| row.key == *focused));
        Ok(TreeDump {
            tree_seq: self.tree_seq,
            node_count,
            focus,
            nodes,
        })
    }

    // --- Inspector overlay (§13, M8) ---------------------------------------

    /// Start the overlay session (§7 `Inspect::EnableOverlay`): the
    /// adapter composites hover outlines + interactive-role badges from
    /// the current tree indexes at present time. The plan refreshes on
    /// every pump while the session is on; [`Session::pump`] keeps the
    /// zero-polling contract for sessions that never enabled it.
    ///
    /// Adapters without an overlay surface report `Unsupported` (§6.2) —
    /// the session stays off.
    pub fn inspect_enable_overlay(&mut self) -> Result<(), CoreError> {
        // Fresh tree first (consistency, like `resolve`): the badges
        // describe the tree the client sees, not one pump behind it.
        self.pump();
        let plan = self.build_overlay_plan();
        self.adapter
            .show_overlay(Some(&plan))
            .map_err(adapter_error)?;
        self.overlay_active = true;
        Ok(())
    }

    /// End the overlay session (§7 complement `Inspect::DisableOverlay`):
    /// stops compositing and drops the highlight. A later `Highlight`
    /// starts a fresh session (highlight implies enable).
    pub fn inspect_disable_overlay(&mut self) -> Result<(), CoreError> {
        self.overlay_active = false;
        self.highlight = None;
        self.adapter.show_overlay(None).map_err(adapter_error)?;
        Ok(())
    }

    /// Aim the hover outline at the node a selector resolves to (§7
    /// `Inspect::Highlight(handle)`, kit shape): strict-mode resolution,
    /// then the facts the inspector UIs print. Implies
    /// [`Session::inspect_enable_overlay`].
    pub fn inspect_highlight(
        &mut self,
        selector: &Selector,
    ) -> Result<guiwright_inspect::codegen::NodeFacts, CoreError> {
        let resolved = self.resolve(selector)?;
        let key = resolved.key;
        self.inspect_highlight_key(Some(key))?;
        let facts = self
            .tree
            .node(&key)
            .map(|node| node_facts(&key, &node, &self.tree))
            .ok_or(CoreError::UnknownNode { key })?;
        Ok(facts)
    }

    /// The wire shape of [`Session::inspect_highlight`] (§7
    /// `Inspect::Highlight`): the client addresses the node by its
    /// resolved handle. `None` clears the outline and keeps the overlay
    /// session (badges stay live).
    pub fn inspect_highlight_key(
        &mut self,
        node: Option<NodeKey>,
    ) -> Result<Option<guiwright_inspect::codegen::NodeFacts>, CoreError> {
        // Validate before touching state: an unknown handle composites
        // nothing (§7 "old clients get clean errors" discipline).
        if let Some(key) = node {
            if self.tree.node(&key).is_none() {
                return Err(CoreError::UnknownNode { key });
            }
        }
        self.highlight = node;
        if self.overlay_active {
            self.pump(); // one rendezvous refreshes + pushes the plan
        } else {
            self.inspect_enable_overlay()?;
        }
        match node {
            Some(key) => self
                .tree
                .node(&key)
                .map(|n| node_facts(&key, &n, &self.tree))
                .ok_or(CoreError::UnknownNode { key })
                .map(Some),
            None => Ok(None),
        }
    }

    /// Drop the hover outline; the overlay session stays on (badges keep
    /// tracking the tree).
    pub fn inspect_clear_highlight(&mut self) -> Result<(), CoreError> {
        self.inspect_highlight_key(None).map(|_| ())
    }

    /// Is the inspector overlay session on?
    pub fn overlay_active(&self) -> bool {
        self.overlay_active
    }

    /// Build the plan from the live tree (§13 "badges from the current
    /// tree indexes"): every node's facts feed
    /// [`guiwright_inspect::overlay::OverlayPlan::from_facts`], the hover
    /// outline rides the last [`Session::inspect_highlight_key`] target.
    /// Interactive-only badges (§13 default for live sessions) — the
    /// deep-inspect full-tree mode lands with the viewer.
    fn build_overlay_plan(&self) -> guiwright_inspect::overlay::OverlayPlan {
        let facts = self
            .tree
            .all_nodes()
            .iter()
            .filter_map(|key| {
                self.tree
                    .node(key)
                    .map(|node| node_facts(key, &node, &self.tree))
            })
            .collect::<Vec<_>>();
        guiwright_inspect::overlay::OverlayPlan::from_facts(facts, self.highlight.as_ref(), true)
    }

    // --- Remote codegen (§13, M4) -----------------------------------------

    /// Start the interaction → kit-code recorder (§7 `Inspect::StartRecording`).
    /// Refuses while a recording is already active (clean `Unsupported`-style
    /// error, mirroring the video domain's idempotence rules).
    pub fn codegen_start(&mut self) -> Result<(), CoreError> {
        if self.codegen.is_some() {
            return Err(CoreError::Other(
                "codegen recording is already active".into(),
            ));
        }
        self.codegen = Some(guiwright_inspect::codegen::CodegenRecorder::new());
        Ok(())
    }

    /// Stop the recorder and fetch the generated kit code (§7
    /// `Inspect::StopRecording` → `Codegen { code, warnings }`).
    pub fn codegen_stop(&mut self) -> Result<(String, Vec<String>), CoreError> {
        let recorder = self
            .codegen
            .take()
            .ok_or_else(|| CoreError::Other("no codegen recording is active".into()))?;
        Ok(recorder.finish())
    }

    /// Is a codegen recording currently active?
    pub fn codegen_active(&self) -> bool {
        self.codegen.is_some()
    }

    /// Record one applied GWP action into the codegen recorder (§13
    /// "captured at the adapter tap"): facts come from the session's tree
    /// service, the §13 cost model picks the minimal stable selector.
    /// `Scroll` is a raw-input gesture (§9) with no target node — the
    /// gesture vocabulary records through `perform_gesture`/`send_input`
    /// instead (the §13-over-§9 path).
    ///
    /// Called with the *pre-action* tree state: the node is exactly what
    /// the client targeted, before the action's own side effects land.
    fn codegen_action_facts(
        &self,
        key: &NodeKey,
        action: &SemAction,
    ) -> Option<(
        &'static str,
        Option<String>,
        guiwright_inspect::codegen::NodeFacts,
    )> {
        self.codegen.as_ref()?;
        // (action-name, argument) in the kit's locator vocabulary.
        let (kind, argument): (&str, Option<String>) = match action {
            SemAction::Click => ("click", None),
            SemAction::DoubleClick => ("dblclick", None),
            SemAction::SetValue { text } => ("fill", Some(text.clone())),
            SemAction::Focus => ("focus", None),
            SemAction::Blur => ("blur", None),
            SemAction::Hover => ("hover", None),
            SemAction::Press { key, .. } => ("press", Some(key.clone())),
            SemAction::Scroll { .. } => return None,
            SemAction::Check => ("check", None),
            SemAction::Uncheck => ("uncheck", None),
            SemAction::SelectOption { option } => ("select_option", Some(option.clone())),
            SemAction::ScrollIntoView => ("scroll_into_view_if_needed", None),
        };
        let node = self.tree.node(key);
        let facts = guiwright_inspect::codegen::NodeFacts {
            key: *key,
            role: node.as_ref().map(|n| format!("{:?}", n.role())),
            name: node.as_ref().and_then(accesskit_consumer::NodeRef::label),
            label: node.as_ref().and_then(accesskit_consumer::NodeRef::label),
            value: node.as_ref().and_then(accesskit_consumer::NodeRef::value),
            test_id: self.tree.test_id_of(key).map(str::to_string),
            bounds: None,
        };
        Some((kind, argument, facts))
    }

    /// Land a prepared codegen line (see [`Session::codegen_action_facts`]).
    fn codegen_record(
        &mut self,
        kind: &str,
        argument: Option<&str>,
        facts: &guiwright_inspect::codegen::NodeFacts,
    ) {
        let Some(mut recorder) = self.codegen.take() else {
            return;
        };
        // The session-side tap records the shared session surface (the
        // wire's codegen domain): a connection's window target is
        // per-connection state the recorder does not model, so the line
        // is emitted unscoped — the kit's window-handle surface records
        // its own scoped lines at the App tap.
        if let Err(err) = recorder.record(kind, argument, facts, &self.tree, None) {
            tracing::debug!(%err, action = %kind, "codegen: no stable selector");
        }
        self.codegen = Some(recorder);
    }

    /// Pump until the app is quiescent or the deadline hits (§6.1 "pump
    /// until quiescent"). Used at session start and after clock jumps.
    pub fn settle(&mut self, deadline: Instant) -> PumpSummary {
        let mut total = PumpSummary::default();
        loop {
            if Instant::now() >= deadline {
                break;
            }
            let s = self.pump();
            total.frames_presented += s.frames_presented;
            total.tree_changed |= s.tree_changed;
            total.quiescent = s.quiescent;
            if s.quiescent {
                break;
            }
        }
        total
    }

    /// Resolve a selector against the current tree (strict mode). A pump is
    /// performed first so freshly-queued diffs are visible — resolve stays
    /// consistent with the adapter's latest state.
    pub fn resolve(&mut self, selector: &Selector) -> Result<Resolved, CoreError> {
        self.pump();
        self.tree.resolve(selector)
    }

    /// Resolve returning all matches (no strict check).
    pub fn resolve_all(&mut self, selector: &Selector) -> Result<Vec<Resolved>, CoreError> {
        self.pump();
        self.tree.resolve_all(selector)
    }

    /// The hit-test read (§8.3's "receives events" mechanism as a public
    /// read, M32): which node occupies the point — window-relative
    /// physical px, the same space the tree's bounds speak (the dump
    /// rows' `bounds`, the resolve rects), so a caller can hit inside a
    /// rect it just resolved. A pump runs first (consistency, like
    /// `resolve`); the session's resolve scope narrows the answer (the
    /// §16 v0.4 scoping rule — the GWP server and the kit's window
    /// handles set the scope around the call); empty space answers
    /// `None` — the read is total, never an error. The hit carries the
    /// same record the resolution pipeline returns (identity +
    /// generation + bounds), directly usable as a pre-resolved action
    /// handle.
    pub fn hit_test(&mut self, x: f64, y: f64) -> Result<Option<Resolved>, CoreError> {
        self.pump();
        let key = self
            .tree
            .hit_test_scoped(Point::new(x, y), self.tree.scope());
        Ok(key.map(|key| Resolved {
            key,
            generation: self.tree.generation(&key),
            bounds: self.tree.node(&key).and_then(|n| n.bounding_box()),
        }))
    }

    /// The node-describe read (§8.1's identity facts as a public read,
    /// M36 — the m32 record's standing gap): one node's facts — role,
    /// accessible name, value, bounds — for a handle the caller already
    /// holds. A pump runs first (consistency, like `resolve`); the
    /// boundary is the [`Session::apply_action`] guard's exact shape —
    /// `generation` is the generation the handle was minted at, and a
    /// node that left and re-entered the tree since has moved on
    /// (`CoreError::StaleNode`), while a handle the tree does not know
    /// is `CoreError::UnknownNode`. Handle-addressed, so no window
    /// scope applies: the handle IS the node, unlike a point
    /// (ambiguous) or a selector (the tree answers). The row carries the
    /// description fact too (M64) — the wire's M36 `Described` encoding
    /// stays byte-pinned; the fact rides the appended identity read.
    pub fn describe(
        &mut self,
        node: &NodeKey,
        generation: u32,
    ) -> Result<NodeDescription, CoreError> {
        self.pump();
        let resolved = Resolved {
            key: *node,
            generation,
            bounds: None,
        };
        self.tree.check_generation(&resolved)?;
        let current = self.tree.generation(node);
        let n = self
            .tree
            .node(node)
            .ok_or(CoreError::UnknownNode { key: *node })?;
        Ok(NodeDescription {
            key: *node,
            generation: current,
            role: format!("{:?}", n.role()),
            name: n.label(),
            value: n.value(),
            bounds: n.bounding_box().map(|r| [r.x0, r.y0, r.x1, r.y1]),
            description: n.description(),
        })
    }

    /// The identity-state read (§8.1's state facts at handle width, M68 —
    /// the m67 record's named standing gap: "no state flags on the
    /// identity row: the checked/focused/enabled facts ride the dump
    /// rows and the kit assertion vocabulary"): the [`Session::describe`]
    /// identity facts plus the state three, for a handle the caller
    /// already holds. The boundary is [`Session::describe`]'s exact
    /// shape — a pump runs first (consistency), the generation guard
    /// rejects a recycled id (`CoreError::StaleNode`) and a dead one
    /// (`CoreError::UnknownNode`). The facts are the core check
    /// vocabulary's shapes at fact width: `focused` is
    /// [`TreeService::focus`] equality (the `Check::Focused` read),
    /// `enabled` is `!node.is_disabled()` (the `Check::Enabled` /
    /// `Check::Disabled` read) and `checked` is the AccessKit tri-state
    /// beside `NotCheckable` (the `Check::Checked` read's fail-fast
    /// shape as a total fact, never an error).
    pub fn describe_state(
        &mut self,
        node: &NodeKey,
        generation: u32,
    ) -> Result<NodeStateDescription, CoreError> {
        let row = self.describe(node, generation)?;
        let focused = self.tree.focus() == Some(*node);
        let n = self
            .tree
            .node(node)
            .ok_or(CoreError::UnknownNode { key: *node })?;
        Ok(NodeStateDescription {
            row,
            focused,
            enabled: !n.is_disabled(),
            checked: n.toggled().map_or(CheckedStateV1::NotCheckable, Into::into),
        })
    }

    /// The describe-all read (M39 — the m37 record's standing gap): the
    /// non-strict enumeration of `selector`'s current match set, each row
    /// carrying the [`Session::describe`] identity facts — the
    /// [`Session::resolve_all`] walk's rows plus the facts, one pass
    /// instead of one describe round trip per row. Snapshot semantics
    /// (the m30 rule): the read never waits, an empty set answers with
    /// an empty list. Scope discipline: the caller sets the window
    /// scope before calling (the server's set/read/clear rendezvous, the
    /// resolve-all arm's exact shape) — the walk narrows like every
    /// resolve path, and the rows' generations are current (freshly
    /// resolved, no stale-guard path). The rows carry the description
    /// fact too (M64) — the wire's M39 `DescribedAll` encoding stays
    /// byte-pinned; the fact rides the appended identity read. A tree
    /// that dropped a walk row between resolve and read answers the
    /// typed `UnknownNode`, never a panic (the resolve-then-lookup
    /// invariant is the tree's to keep; the error is the caller's to
    /// see — the m70 read's honesty, carried back to this body).
    pub fn describe_all(&mut self, selector: &Selector) -> Result<Vec<NodeDescription>, CoreError> {
        self.pump();
        let resolved = self.tree.resolve_all(selector)?;
        resolved
            .into_iter()
            .map(|row| {
                let n = self
                    .tree
                    .node(&row.key)
                    .ok_or(CoreError::UnknownNode { key: row.key })?;
                Ok(NodeDescription {
                    key: row.key,
                    generation: row.generation,
                    role: format!("{:?}", n.role()),
                    name: n.label(),
                    value: n.value(),
                    bounds: n.bounding_box().map(|r| [r.x0, r.y0, r.x1, r.y1]),
                    description: n.description(),
                })
            })
            .collect()
    }

    /// The describe-all identity-state read (§8.1's state facts at set
    /// width, M70 — the m68/m69 records' named standing gap: "no state
    /// facts at *set* width: the `DescribeAllIdentity` rows stay
    /// identity-row shaped; a state-fact set widening lands when a
    /// consumer asks — the same append-only move, its own domain"): the
    /// non-strict enumeration of `selector`'s current match set, each row
    /// carrying the [`Session::describe_state`] facts — the
    /// [`Session::describe_all`] walk's rows plus the state three, one
    /// pass instead of one state read per row. Snapshot semantics (the
    /// m30 rule): the read never waits, an empty set answers with an
    /// empty list. Scope discipline: the caller sets the window scope
    /// before calling (the server's set/read/clear rendezvous, the
    /// resolve-all arm's exact shape) — the walk narrows like every
    /// resolve path, and the rows' generations are current (freshly
    /// resolved, no stale-guard path). The state facts ride beside the
    /// walk rows, never instead of them: the M64 `describe_all` body
    /// stays untouched (the m68 compose-don't-widen rule at set width).
    pub fn describe_all_state(
        &mut self,
        selector: &Selector,
    ) -> Result<Vec<NodeStateDescription>, CoreError> {
        let rows = self.describe_all(selector)?;
        rows.into_iter()
            .map(|row| {
                let focused = self.tree.focus() == Some(row.key);
                let n = self
                    .tree
                    .node(&row.key)
                    .ok_or(CoreError::UnknownNode { key: row.key })?;
                Ok(NodeStateDescription {
                    row,
                    focused,
                    enabled: !n.is_disabled(),
                    checked: n.toggled().map_or(CheckedStateV1::NotCheckable, Into::into),
                })
            })
            .collect()
    }

    /// The describe-all effective-editable read (§8.1's effective
    /// read-only fact over the walk, m28's deferred half — the m54-family
    /// pattern's last uncovered assertion family): the non-strict
    /// enumeration of `selector`'s current match set, each row carrying
    /// the [`Session::describe_state`] facts plus the effective editable
    /// fact the kit's `to_be_editable` / `to_be_readonly` rows read —
    /// the core `Check::Editable` check's one boolean (the AccessKit
    /// `read_only` flag, the consumer's role rules, the unsupported-
    /// roles set), evaluated per row against the same consumer tree the
    /// kit's assertions run on. Snapshot semantics (the m30 rule): the
    /// read never waits, an empty set answers with an empty list. Scope
    /// discipline: the caller sets the window scope before calling (the
    /// server's set/read/clear rendezvous, the resolve-all arm's exact
    /// shape) — the walk narrows like every resolve path, and the rows'
    /// generations are current (freshly resolved, no stale-guard path).
    /// The effective fact rides beside the walk rows, never instead of
    /// them: the M64/M68 `describe_all` bodies stay untouched (the m68
    /// compose-don't-widen rule at set width).
    pub fn describe_all_editable(
        &mut self,
        selector: &Selector,
    ) -> Result<Vec<NodeEditableDescription>, CoreError> {
        let rows = self.describe_all_state(selector)?;
        rows.into_iter()
            .map(|state| {
                let editable = matches!(
                    guiwright_core::actionability::evaluate(
                        &self.tree,
                        &state.row.key,
                        &Check::Editable,
                    ),
                    CheckStatus::Pass
                );
                Ok(NodeEditableDescription { state, editable })
            })
            .collect()
    }

    // --- Window targets (§16 v0.4 multi-window, M6) -----------------------

    /// The session's window targets (§16 v0.4): adapter-reported metadata
    /// (handle / title / focus). Single-window adapters report exactly one
    /// `main` target.
    pub fn windows(&mut self) -> Vec<crate::adapter::WindowInfo> {
        self.adapter.windows()
    }

    /// Validate a window handle and map it to its scope root (§16 v0.4
    /// "targets per window"): `Ok(None)` = the whole tree (the `main`
    /// target of a graft-free app, or an empty handle); `Ok(Some(root))` =
    /// resolve only inside that window's subtree; `Err(UnknownWindow)` =
    /// the handle is not a live target. The **tree** is the source of
    /// truth — an adapter metadata entry without tree content is not a
    /// usable target.
    pub fn window_scope(&self, handle: &str) -> Result<Option<NodeKey>, CoreError> {
        self.tree.window_scope(handle)
    }

    /// Narrow every resolution path (resolve, waiters, `expect`) to a
    /// window subtree until [`Session::clear_resolve_scope`]. The GWP
    /// server sets this around a scoped request and clears it after — the
    /// rendezvous model keeps the session single-threaded, so no request
    /// can observe a half-applied scope.
    pub fn set_resolve_scope(&mut self, scope: Option<NodeKey>) {
        self.tree.set_scope(scope);
    }

    /// Drop the window scope (back to the unscoped, whole-tree surface).
    pub fn clear_resolve_scope(&mut self) {
        self.tree.set_scope(None);
    }

    // --- Raw input & gestures (§9 pipeline, M7) -------------------------

    /// The session's default window target (§9): the first target the
    /// adapter reports — a single-window adapter's `main`, a multi-window
    /// adapter's primary window. Unscoped injections land here.
    pub fn default_window(&mut self) -> Result<String, CoreError> {
        self.windows()
            .into_iter()
            .next()
            .map(|w| w.handle)
            .ok_or_else(|| CoreError::Other("session has no window targets".into()))
    }

    /// Resolve the input target (§9 coordinates are window-relative):
    /// an explicit handle is validated against the tree (the source of
    /// truth, §16 v0.4); `None` (or empty) selects the session default.
    fn input_target(&mut self, window: Option<&str>) -> Result<String, CoreError> {
        match window {
            Some(handle) if !handle.is_empty() => {
                self.window_scope(handle)?;
                Ok(handle.to_string())
            }
            _ => self.default_window(),
        }
    }

    /// Inject a batch of raw input events into a window's pipeline (§9).
    /// Coordinates are logical px relative to that window; the batch
    /// applies inside the next frame (one rendezvous pump, §15.4) and the
    /// returned frame seq is the `InputQueued` reply's. An empty batch is
    /// an honest no-op that still pumps.
    pub fn send_input(
        &mut self,
        events: &[InputEvent],
        window: Option<&str>,
    ) -> Result<u64, CoreError> {
        let target = self.input_target(window)?;
        // §13 over §9: raw pointer primitives record while a codegen
        // recording runs (keyboard primitives ride the gesture vocabulary,
        // see `codegen_event_call`). Rendered before the batch moves into
        // the adapter, landed after the rendezvous pump confirms it.
        let recorded: Vec<_> = if self.codegen.is_some() {
            events.iter().filter_map(codegen_event_call).collect()
        } else {
            Vec::new()
        };
        // The §12 ghost-replay facts: one row per input event, the
        // structured pointer/key facts beside the prose.
        let facts: Vec<_> = events.iter().map(input_facts).collect();
        self.inject(events, &target)?;
        self.pump();
        let frame = self.frame_seq;
        if self.trace.is_some() {
            for (pointer, key, detail) in &facts {
                if let Some(rec) = self.trace.as_mut() {
                    rec.input_event(frame, "input", detail.clone(), *pointer, key.clone());
                }
            }
        }
        for (surface, call) in recorded {
            let line = codegen_line(surface, &call, window);
            self.codegen_input_line(line, None);
        }
        Ok(self.frame_seq)
    }

    /// Synthesize and apply a high-level gesture (§9): the adapter's
    /// pacing table drives the synthesis (§18 "per-adapter gesture pacing
    /// tables"), the batch rides the same per-window injection as
    /// [`Session::send_input`], one rendezvous pump applies it.
    pub fn perform_gesture(
        &mut self,
        gesture: &Gesture,
        window: Option<&str>,
    ) -> Result<GestureOutcome, CoreError> {
        let pacing = self.adapter.gesture_pacing();
        let events = synthesize(gesture, &pacing);
        if events.is_empty() {
            return Err(CoreError::Other(
                "gesture synthesizes no events (click count 0?)".into(),
            ));
        }
        let target = self.input_target(window)?;
        let count = events.len();
        // The §12 ghost-replay facts ride the synthesized batch: the
        // pointer path (move/down/up per the pacing synthesis) and the
        // key beats land as fact rows on the applied frame.
        let facts: Vec<_> = events.iter().map(input_facts).collect();
        self.inject(&events, &target)?;
        self.pump();
        let frame = self.frame_seq;
        if self.trace.is_some() {
            for (pointer, key, detail) in &facts {
                if let Some(rec) = self.trace.as_mut() {
                    rec.input_event(frame, "gesture", detail.clone(), *pointer, key.clone());
                }
            }
        }
        // §13 over §9: the applied gesture records as kit code (the
        // promise the semantic-action path carried since M0 — raw input is
        // recorded in the gesture milestone). Recorded only after the
        // batch actually applied; a failed gesture records nothing.
        if self.codegen.is_some() {
            let (surface, call, warning) = codegen_call(gesture);
            let line = codegen_line(surface, &call, window);
            self.codegen_input_line(line, warning);
        }
        Ok(GestureOutcome {
            applied_at_frame: self.frame_seq,
            events: count,
            detail: gesture_detail(gesture, count),
        })
    }

    /// Land one raw-input codegen line (§13): pre-rendered by the
    /// [`crate::gesture`] renderer, no selector to validate.
    fn codegen_input_line(&mut self, line: String, warning: Option<String>) {
        let Some(mut recorder) = self.codegen.take() else {
            return;
        };
        if let Some(warning) = warning {
            recorder.warn(warning);
        }
        recorder.record_raw(line);
        self.codegen = Some(recorder);
    }

    /// Forward a synthesized/raw batch through the adapter's window-aware
    /// hook (§9 fidelity rule: synthetic events enter at the same choke
    /// point as OS events).
    fn inject(&mut self, events: &[InputEvent], target: &str) -> Result<(), CoreError> {
        for ev in events {
            self.adapter
                .input_window(target, ev.clone())
                .map_err(adapter_error)?;
        }
        Ok(())
    }

    /// The event-driven wait loop (§15.3): pump → feed events → re-check.
    ///
    /// Waiters only progress on events; each pump feeds at most one event
    /// (the newest world change). Nothing is fed twice, and when the pump
    /// produced nothing new the waiter is not consulted at all — that is
    /// the zero-polling contract in practice.
    ///
    /// Generalized in M22 (§16 assertions row) to drive **any** waiter
    /// state machine: the check-list waiter (`wait_for`) and the
    /// selector-level count waiter (`wait_count`) ride the same cadence.
    /// The timeout error names the waiter's own description plus, when the
    /// waiter can name one, what it was stuck on (`stuck_on` — the M17
    /// convention).
    fn wait_with(
        &mut self,
        waiter: &mut dyn Waiter,
        selector: &Selector,
        deadline: Instant,
        operation: Option<String>,
    ) -> Result<Option<Resolved>, CoreError> {
        let configured = deadline.saturating_duration_since(Instant::now());

        // Initial evaluation against the current tree — many waits finish
        // without pumping at all.
        match waiter.on_event(WaiterEvent::Initial, &self.tree) {
            WaitOutcome::Satisfied(resolved) => return Ok(resolved),
            WaitOutcome::Failed(failure) => {
                return Err(wait_failure(selector, &failure, &self.tree));
            }
            WaitOutcome::Pending => {}
        }

        loop {
            if Instant::now() >= deadline {
                // The operation header: the caller's assertion-shaped form
                // when one was handed in (the `expect` builder's header —
                // `not (visible — …)`), the waiter's own description
                // otherwise. A waiter that can name its mismatch embeds it
                // (the M17 stuck convention); a waiter whose condition
                // currently holds (the negated forms) names what still
                // holds instead (the m24 satisfied-state accessor).
                let mut header = operation.unwrap_or_else(|| waiter.describe());
                if let Some(stuck) = waiter.stuck_on() {
                    header = format!("{header} ({stuck})");
                } else if let Some(held) = waiter.held_on() {
                    header = format!("{header} (still {held})");
                }
                return Err(CoreError::Timeout {
                    operation: header,
                    timeout: configured,
                    last: Box::new(self.tree.summary()),
                });
            }
            let last_diff = self.tree.last_diff().clone();
            let last_frame = self.tree.last_frame();
            self.pump();

            // Feed the newest event produced by this pump, if any.
            let diff = self.tree.last_diff();
            let event = if !diff.is_empty() && diff != &last_diff {
                Some(WaiterEvent::TreeChanged(diff))
            } else if let Some(info) = self.tree.last_frame() {
                let frame_is_new = last_frame.is_none_or(|prev| info.seq > prev.seq);
                frame_is_new.then_some(WaiterEvent::FramePresented {
                    seq: info.seq,
                    hash: info.hash,
                })
            } else {
                None
            };

            if let Some(ev) = event {
                match waiter.on_event(ev, &self.tree) {
                    WaitOutcome::Satisfied(resolved) => return Ok(resolved),
                    WaitOutcome::Failed(failure) => {
                        return Err(wait_failure(selector, &failure, &self.tree));
                    }
                    WaitOutcome::Pending => {}
                }
            }
        }
    }

    /// The check-list wait (§8.3): re-resolve `selector` on every world
    /// change and advance the ordered checks — the loop every locator
    /// action and node-level assertion drives.
    pub fn wait_for(
        &mut self,
        selector: &Selector,
        checks: Vec<Check>,
        deadline: Instant,
    ) -> Result<WaitResolved, CoreError> {
        let mut waiter = ChecksWaiter::new(selector.clone(), checks);
        self.wait_with(&mut waiter, selector, deadline, None)
            .map(|resolved| resolved.map_or(WaitResolved::Absent, WaitResolved::Node))
    }

    /// The count wait (§16 assertions row, M22): drive a
    /// [`CountWaiter`] — the selector-level waiter — through the same
    /// zero-polling loop. Never strict: the point is the size of the match
    /// set, not one node, and the mismatch is waitable (nodes stream in
    /// and out). The timeout error reads
    /// `count N — {selector} (found M)`.
    pub fn wait_count(
        &mut self,
        selector: &Selector,
        expected: usize,
        deadline: Instant,
    ) -> Result<(), CoreError> {
        self.wait_count_match(selector, CountMatch::Exact(expected), deadline)
    }

    /// The comparator count wait (§16 assertions row, M25): the M22
    /// count waiter generalized over [`CountMatch`] — the exact form and
    /// the one-sided comparators ride the same zero-polling loop, the
    /// comparator named in the timeout header
    /// (`count > 3 — {selector} (found 2)`).
    pub fn wait_count_match(
        &mut self,
        selector: &Selector,
        comparison: CountMatch,
        deadline: Instant,
    ) -> Result<(), CoreError> {
        let mut waiter = CountWaiter::with_match(selector.clone(), comparison);
        self.wait_with(&mut waiter, selector, deadline, None)
            .map(|_| ())
    }

    /// The negated check-list wait (§16 assertions row, M24): the
    /// [`ChecksWaiter`] wrapped in the [`NotWaiter`] decorator — the
    /// positive condition holding is exactly what keeps the negated
    /// assertion waiting, and the decorator keeps strict-mode and
    /// fail-fast outcomes failing. The outcome never carries a node (the
    /// positive resolution is precisely what the negation rejects), so
    /// unlike `wait_for` this returns `Result<(), CoreError>` directly.
    /// `operation` is the assertion-shaped header the caller wants on a
    /// timeout (`not (visible — …)`, the [`crate::session::ExpectBuilder`]
    /// header) — `None` falls back to the decorator's own description.
    /// Either way the suffixes ride: a waiter that can name its mismatch
    /// embeds it, and the m24 satisfied-state accessor names what still
    /// holds when the positive form does (`… (still visible)`).
    pub fn wait_not_checks(
        &mut self,
        selector: &Selector,
        checks: Vec<Check>,
        deadline: Instant,
        operation: Option<String>,
    ) -> Result<(), CoreError> {
        let mut waiter = NotWaiter::new(Box::new(ChecksWaiter::new(selector.clone(), checks)));
        self.wait_with(&mut waiter, selector, deadline, operation)
            .map(|_| ())
    }

    /// The negated count wait (M24): the [`CountWaiter`] under the same
    /// decorator — satisfied while the count *differs*, pending once it
    /// matches. The timeout error reads `not (count N — {selector})`.
    pub fn wait_not_count(
        &mut self,
        selector: &Selector,
        expected: usize,
        deadline: Instant,
    ) -> Result<(), CoreError> {
        self.wait_not_count_match(selector, CountMatch::Exact(expected), deadline)
    }

    /// The negated comparator count wait (M25): the [`CountMatch`]
    /// generalization under the [`NotWaiter`] decorator — satisfied
    /// while the comparison does *not* hold. The timeout error reads
    /// `not (count > 3 — {selector})`.
    pub fn wait_not_count_match(
        &mut self,
        selector: &Selector,
        comparison: CountMatch,
        deadline: Instant,
    ) -> Result<(), CoreError> {
        let mut waiter = NotWaiter::new(Box::new(CountWaiter::with_match(
            selector.clone(),
            comparison,
        )));
        self.wait_with(&mut waiter, selector, deadline, None)
            .map(|_| ())
    }

    /// expect()-style assertion with retry-until-timeout semantics (§16).
    pub fn expect(&mut self, selector: Selector) -> ExpectBuilder<'_, A> {
        ExpectBuilder {
            session: self,
            selector,
            timeout: DEFAULT_TIMEOUT,
            window: None,
            negated: false,
        }
    }

    /// Run `op` with every resolution path narrowed to `window`'s subtree
    /// (§16 v0.4 "targets per window"): the handle is validated against
    /// the tree (the source of truth — an adapter metadata entry without
    /// tree content is not a usable target), the scope is set, `op` runs,
    /// and the scope is cleared on every path. This is the set/act/clear
    /// rendezvous pattern the GWP server applies around scoped requests,
    /// published as one method so embedded consumers (the kit's
    /// window-handle surface) get identical semantics.
    pub fn scoped<R>(
        &mut self,
        window: &str,
        op: impl FnOnce(&mut Self) -> Result<R, CoreError>,
    ) -> Result<R, CoreError> {
        let scope = self.window_scope(window)?;
        self.set_resolve_scope(scope);
        let result = op(self);
        self.clear_resolve_scope();
        result
    }

    /// Run a semantic action with full actionability checking (§8.3–§8.4).
    /// Force mode skips stability + hit-test checks.
    pub fn perform_action(
        &mut self,
        selector: &Selector,
        action: SemAction,
        opts: &ActionOpts,
    ) -> Result<ActionOutcome, CoreError> {
        let deadline = Instant::now() + opts.timeout;
        let checks = action_checks(opts.force);
        let resolved = self.wait_for(selector, checks, deadline)?.into_node()?;
        // Generation guard (§8.2): the identity must still be live at act
        // time — no ABA through id recycling.
        self.tree.check_generation(&resolved)?;

        // §8.4: hover/move/drag/scroll are NOT semantic actions — they ride
        // the real input pipeline with coordinates from the resolved bounds.
        let outcome = match (&action, resolved.bounds) {
            (SemAction::Hover, Some(rect)) => {
                self.adapter
                    .input(InputEvent::PointerMove {
                        x: f64::midpoint(rect.x0, rect.x1),
                        y: f64::midpoint(rect.y0, rect.y1),
                    })
                    .map_err(adapter_error)?;
                ActionOutcome {
                    applied_at_frame: self.frame_seq,
                    detail: "hovered".into(),
                }
            }
            (SemAction::Scroll { dx, dy }, Some(_rect)) => {
                self.adapter
                    .input(InputEvent::Wheel { dx: *dx, dy: *dy })
                    .map_err(adapter_error)?;
                ActionOutcome {
                    applied_at_frame: self.frame_seq,
                    detail: format!("scrolled ({dx},{dy})"),
                }
            }
            _ => self
                .adapter
                .act(node_id(&resolved.key), action)
                .map_err(adapter_error)?,
        };
        // Apply the action inside the next frame (rendezvous, §15.4): one
        // pump, then done — never spin.
        self.pump();
        Ok(outcome)
    }

    /// Apply a pre-resolved action (the GWP `Action` path, §7): the caller
    /// already holds the node handle + generation from a `Resolve`; the
    /// session validates the generation (at the wire boundary), re-checks
    /// actionability at act time — the tree may have moved on since the
    /// Resolve (§8.3 over the wire, M17) — and applies inside the next
    /// frame. `force` skips the gate; `timeout_ms` bounds it.
    pub fn apply_action(
        &mut self,
        key: NodeKey,
        action: SemAction,
        force: bool,
        timeout_ms: u64,
    ) -> Result<ActionOutcome, CoreError> {
        let checks = action_checks(force);
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        self.wait_key_actionable(&key, &checks, deadline)?;

        // Remote codegen (§13, M4): facts come from the *pre-action* tree —
        // the node is exactly what the client targeted before the action's
        // own side effects land. The embedded path (`perform_action`)
        // records through the kit's own locator taps instead — no double
        // recording.
        let codegen_pending = self.codegen_action_facts(&key, &action);
        let outcome = self
            .adapter
            .act(node_id(&key), action)
            .map_err(adapter_error)?;
        // Frame-boundary rendezvous (§15.4): one pump so the action is
        // applied at a frame before the reply is sent.
        self.pump();
        if let Some((kind, argument, facts)) = codegen_pending {
            self.codegen_record(kind, argument.as_deref(), &facts);
        }
        Ok(outcome)
    }

    /// The pre-resolved actionability gate (§8.3 for the wire `Action`
    /// path, M17): evaluate the ordered checks against a fixed [`NodeKey`]
    /// until they pass or the deadline lands. Mirrors `wait_for`'s
    /// event-shaped cadence — the initial evaluation is free, then one
    /// evaluation per pump (a pump is a frame boundary, §15.4; the mock
    /// presents per pump, real adapters at their frame step) — and the
    /// `Timeout` names the check the node was stuck on, Playwright-report
    /// style. The node identity is already pinned, so there is nothing to
    /// re-resolve, only a world to re-read.
    fn wait_key_actionable(
        &mut self,
        key: &NodeKey,
        checks: &[Check],
        deadline: Instant,
    ) -> Result<(), CoreError> {
        let configured = deadline.saturating_duration_since(Instant::now());
        let mut stability = StabilityTracker::default();
        let mut last_pending: Option<String>;
        match self.eval_key_checks(key, checks, &mut stability)? {
            GateEval::Pass => return Ok(()),
            GateEval::Pending { check, reason } => {
                last_pending = Some(format!("{check} ({reason})"));
            }
        }
        loop {
            if Instant::now() >= deadline {
                let stuck = last_pending.unwrap_or_else(|| "its checks".to_string());
                return Err(CoreError::Timeout {
                    operation: format!(
                        "actionable action on {} — stuck on {stuck}",
                        key.describe()
                    ),
                    timeout: configured,
                    last: Box::new(self.tree.summary()),
                });
            }
            self.pump();
            match self.eval_key_checks(key, checks, &mut stability)? {
                GateEval::Pass => return Ok(()),
                GateEval::Pending { check, reason } => {
                    last_pending = Some(format!("{check} ({reason})"));
                }
            }
        }
    }

    /// One evaluation of the ordered checks against `key`, carrying the
    /// stability tracker across frame boundaries. `Pass` = every check
    /// holds right now; `Pending` names the check the node is stuck on;
    /// a definitively failed check is an immediate `Err`.
    fn eval_key_checks(
        &self,
        key: &NodeKey,
        checks: &[Check],
        stability: &mut StabilityTracker,
    ) -> Result<GateEval, CoreError> {
        for check in checks {
            let status = if matches!(check, Check::Stable) {
                stability.on_frame(&self.tree, key)
            } else {
                guiwright_core::actionability::evaluate(&self.tree, key, check)
            };
            match status {
                CheckStatus::Pass => {}
                CheckStatus::Pending { reason } => {
                    return Ok(GateEval::Pending {
                        check: check.describe(),
                        reason,
                    });
                }
                CheckStatus::Failed { reason } => {
                    return Err(CoreError::Other(format!(
                        "action on {} failed `{}`: {reason}",
                        key.describe(),
                        check.describe(),
                    )));
                }
            }
        }
        Ok(GateEval::Pass)
    }

    /// `locator.click()`.
    pub fn click(&mut self, selector: &Selector) -> Result<ActionOutcome, CoreError> {
        let opts = ActionOpts {
            timeout: self.action_timeout,
            ..Default::default()
        };
        self.perform_action(selector, SemAction::Click, &opts)
    }

    /// `locator.fill(text)`.
    pub fn fill(&mut self, selector: &Selector, text: &str) -> Result<ActionOutcome, CoreError> {
        let opts = ActionOpts {
            timeout: self.action_timeout,
            ..Default::default()
        };
        self.perform_action(
            selector,
            SemAction::SetValue {
                text: text.to_string(),
            },
            &opts,
        )
    }

    /// `locator.hover()`.
    pub fn hover(&mut self, selector: &Selector) -> Result<ActionOutcome, CoreError> {
        let opts = ActionOpts {
            timeout: self.action_timeout,
            ..Default::default()
        };
        self.perform_action(selector, SemAction::Hover, &opts)
    }

    /// `app.clock().fast_forward(dt)` (§14) — through the clock service:
    /// virtual time advances in frame-sized steps until drained, settling
    /// between steps (timers + animations + subscriptions).
    pub fn clock_fast_forward(&mut self, dt: Duration) -> Result<(), CoreError> {
        self.clock(crate::adapter::ClockCmd::FastForward(dt))
            .map(|_| ())
    }

    /// The full clock surface (§14): install / fast-forward / run-for /
    /// pause / resume / set-time / probe, recorded into the ledger so
    /// traces replay timing (§12 `clock.bin`).
    pub fn clock(&mut self, cmd: crate::adapter::ClockCmd) -> Result<ClockReport, CoreError> {
        use crate::adapter::ClockCmd as Cmd;
        let report = match cmd {
            Cmd::InstallVirtual => {
                let state = self
                    .adapter
                    .clock(Cmd::InstallVirtual)
                    .map_err(adapter_error)?;
                self.clock_service
                    .record(LedgerCommand::InstallVirtual, state, self.frame_seq, 0);
                ClockReport { state, steps: 0 }
            }
            Cmd::FastForward(dt) => {
                // §14: advance in frame-sized steps until drained; each
                // step pumps a frame so timers/animations settle.
                let plan = ClockService::plan_steps(dt);
                let mut state = self.adapter.clock(Cmd::Probe).map_err(adapter_error)?;
                for step in &plan {
                    state = self
                        .adapter
                        .clock(Cmd::FastForward(*step))
                        .map_err(adapter_error)?;
                    self.pump();
                    self.clock_service
                        .record(LedgerCommand::FastForward, state, self.frame_seq, 1);
                }
                ClockReport {
                    state,
                    steps: plan.len() as u64,
                }
            }
            Cmd::RunFor(dt) => {
                if self.clock_service.paused() {
                    return Err(CoreError::ClockPaused(
                        "run_for cannot pace real time (§14)",
                    ));
                }
                let state = self.adapter.clock(Cmd::RunFor(dt)).map_err(adapter_error)?;
                self.pump();
                self.clock_service
                    .record(LedgerCommand::RunFor, state, self.frame_seq, 0);
                ClockReport { state, steps: 0 }
            }
            Cmd::Pause => {
                let state = self.adapter.clock(Cmd::Pause).map_err(adapter_error)?;
                self.clock_service
                    .record(LedgerCommand::Pause, state, self.frame_seq, 0);
                ClockReport { state, steps: 0 }
            }
            Cmd::Resume => {
                let state = self.adapter.clock(Cmd::Resume).map_err(adapter_error)?;
                self.clock_service
                    .record(LedgerCommand::Resume, state, self.frame_seq, 0);
                ClockReport { state, steps: 0 }
            }
            Cmd::SetTime(t) => {
                let state = self.adapter.clock(Cmd::SetTime(t)).map_err(adapter_error)?;
                self.clock_service
                    .record(LedgerCommand::SetTime, state, self.frame_seq, 0);
                ClockReport { state, steps: 0 }
            }
            Cmd::Probe => {
                let state = self.adapter.clock(Cmd::Probe).map_err(adapter_error)?;
                ClockReport { state, steps: 0 }
            }
        };
        Ok(report)
    }

    /// The clock service ledger (§12 `clock.bin` payload for the trace).
    pub fn clock_ledger(&self) -> &[crate::clock::ClockLedgerEntry] {
        self.clock_service.ledger()
    }

    // ------------------------------------------------------------------
    // State seams (§14 mock domain)

    /// Register app-boot seams (the `#[seam]` + `register_seams!` output).
    pub fn register_seams(&mut self, registry: &SeamRegistry) {
        self.seams.merge(registry);
    }

    /// The registered seam ids (diagnostics; sorted).
    pub fn seam_ids(&self) -> Vec<&str> {
        self.seams.ids()
    }

    /// Choose which registered seam `reset_state(scope)` runs (default
    /// `"reset_state"`).
    pub fn with_reset_seam(&mut self, id: impl Into<String>) -> &mut Self {
        self.reset_seam = id.into();
        self
    }

    /// Mock-domain override (§7 `Mock::InstallSeam`): preset a canned
    /// response for a seam. `None` = clear the canned response so the real
    /// hook runs again.
    pub fn set_seam_response(&mut self, id: impl Into<String>, response: Option<String>) {
        self.seam_overrides.insert(id.into(), response);
    }

    /// Drop the override for a seam (§7 `Mock::Clear`).
    pub fn clear_seam(&mut self, id: &str) {
        self.seam_overrides.remove(id);
    }

    /// Run a registered seam once: the hook executes **inside the
    /// adapter's runner context** via `run_in` (§14 "state writes need the
    /// runner's context"), then the session pumps a frame so any UI effect
    /// settles. Canned overrides win over the real hook.
    pub fn run_seam(&mut self, id: &str, scope: &str) -> Result<String, CoreError> {
        if let Some(Some(canned)) = self.seam_overrides.get(id) {
            return Ok(canned.clone());
        }
        let hook = self.seams.get(id).ok_or_else(|| {
            CoreError::Other(format!(
                "no seam registered under `{id}` (registered: {:?})",
                self.seams.ids()
            ))
        })?;
        let task = crate::seams::compile_task(hook, scope.to_string());
        let detail = self.adapter.run_in(task).map_err(adapter_error)?;
        self.pump();
        Ok(detail)
    }

    /// Reset app state to a fixture scope (§14 "fixture parity with
    /// Playwright contexts"). Runs the configured reset seam.
    pub fn reset_state(&mut self, scope: &str) -> Result<String, CoreError> {
        let id = self.reset_seam.clone();
        self.run_seam(&id, scope)
    }

    /// Register an explicit test id for a node (`getByTestId`, §8.1) —
    /// the kit exposes it for apps that mint ids outside the adapter.
    pub fn register_test_id(&mut self, key: NodeKey, id: impl Into<String>) {
        self.tree.register_test_id(key, id);
    }

    pub fn tree_seq(&self) -> u64 {
        self.tree_seq
    }

    pub fn frame_seq(&self) -> u64 {
        self.frame_seq
    }
}

fn node_id(key: &NodeKey) -> NodeId {
    match key {
        NodeKey::AccessKit { node, .. } => *node,
        NodeKey::Logical { adapter, id } => {
            // Level-2 identities are delivered to adapters by their numeric
            // handle; AccessKit NodeId carries it losslessly for the
            // adapter-side translation (§6.1 NodeKey normalization).
            tracing::debug!(adapter, id, "logical identity routed through NodeId");
            NodeId(*id)
        }
    }
}

/// Builder for retry-until-timeout assertions on a session (§16).
pub struct ExpectBuilder<'s, A: FrameworkAdapter> {
    session: &'s mut Session<A>,
    selector: Selector,
    timeout: Duration,
    /// The optional window scope (§16 v0.4): when set, every wait-loop
    /// poll resolves only inside that window's subtree — the kit's
    /// window-handle surface aims assertions the way the wire's
    /// `Window::Use` aims a connection.
    window: Option<String>,
    /// The negation modifier (§16 assertions row, M24): `not().to_*`
    /// inverts the terminal assertion through the [`NotWaiter`]
    /// decorator. Set-once, like the core builder's.
    negated: bool,
}

impl<A: FrameworkAdapter> ExpectBuilder<'_, A> {
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Aim the assertion at one window target (§16 v0.4): resolution is
    /// scoped for the duration of the wait loop and the scope is cleared
    /// on every path (the server's set/act/clear rendezvous pattern).
    /// The handle is validated at act time — a dead target fails with
    /// `UnknownWindow`, not with a cross-window hit.
    pub fn with_window(mut self, window: Option<String>) -> Self {
        self.window = window;
        self
    }

    /// The negation modifier (§16 assertions row, M24):
    /// `expect(locator).not().to_be_visible()` — the terminal assertion
    /// is inverted through the [`NotWaiter`] decorator (satisfied while
    /// the positive condition does not hold; strict-mode and fail-fast
    /// outcomes keep failing). Set-once: calling it again changes
    /// nothing.
    pub fn not(mut self) -> Self {
        self.negated = true;
        self
    }

    /// The Playwright-shaped failure header: the (possibly negated)
    /// assertion name plus the locator it was built from.
    fn header(&self, name: &str) -> String {
        if self.negated {
            format!("not ({name} — {})", self.selector.render())
        } else {
            format!("{name} — {}", self.selector.render())
        }
    }

    fn run(self, checks: Vec<Check>, name: &str) -> Result<(), CoreError> {
        let deadline = Instant::now() + self.timeout;
        // The scope resolves at act time (the M17 discipline): the tree is
        // the source of truth, so a window closed between aim and assert
        // fails here instead of resolving across windows.
        let scope = match &self.window {
            None => None,
            Some(handle) => self.session.window_scope(handle)?,
        };
        self.session.set_resolve_scope(scope);
        let header = self.header(name);
        let result = if self.negated {
            // The negated header rides into the wait loop (the assertion
            // name plus the locator — errors must name what was being
            // waited for, §8.3) so the timeout keeps the decorator's
            // stuck/still suffixes under the inversion: the m24
            // satisfied-state accessor names what still holds
            // (`not (visible — …) (still visible)`).
            self.session
                .wait_not_checks(&self.selector, checks, deadline, Some(header))
        } else {
            self.session
                .wait_for(&self.selector, checks, deadline)
                .map(|_| ())
                .map_err(|e| match e {
                    // Keep the Playwright-shaped failure header on the
                    // positive path: the check-list waiter's own
                    // description is selector-first (a pending check has
                    // no stuck/still suffix to preserve — the header
                    // carries the whole context).
                    CoreError::Timeout { last, .. } => CoreError::Timeout {
                        operation: header,
                        timeout: self.timeout,
                        last,
                    },
                    other => other,
                })
        };
        self.session.clear_resolve_scope();
        result
    }

    pub fn to_be_visible(self) -> Result<(), CoreError> {
        self.run(vec![Check::Visible], "visible")
    }

    pub fn to_be_hidden(self) -> Result<(), CoreError> {
        self.run(vec![Check::Hidden], "hidden")
    }

    pub fn to_be_enabled(self) -> Result<(), CoreError> {
        self.run(vec![Check::Enabled], "enabled")
    }

    pub fn to_be_disabled(self) -> Result<(), CoreError> {
        self.run(vec![Check::Disabled], "disabled")
    }

    pub fn to_be_focused(self) -> Result<(), CoreError> {
        self.run(vec![Check::Focused], "focused")
    }

    pub fn to_be_checked(self) -> Result<(), CoreError> {
        self.run(vec![Check::Checked(accesskit::Toggled::True)], "checked")
    }

    pub fn to_be_unchecked(self) -> Result<(), CoreError> {
        self.run(vec![Check::Checked(accesskit::Toggled::False)], "unchecked")
    }

    pub fn to_be_checked_mixed(self) -> Result<(), CoreError> {
        self.run(
            vec![Check::Checked(accesskit::Toggled::Mixed)],
            "mixed-checked",
        )
    }

    /// `expect(locator).toBeEditable()` (§16 assertions row, M28): the
    /// consumer's effective read-only state reports editable — the
    /// AccessKit `read_only` flag plus the role rules the consumer applies
    /// (`should_have_read_only_state_by_default` and the read-only-
    /// supported set). The mismatch is waitable (an input that has not
    /// flipped yet stays Pending — the predicate is total, so there is no
    /// fail-fast arm), and the timeout error names the assertion, the
    /// locator and the state the last evaluation found.
    pub fn to_be_editable(self) -> Result<(), CoreError> {
        self.run(vec![Check::Editable], "editable")
    }

    /// `expect(locator).not().toBeEditable()` as a direct assertion (M28):
    /// the negated pair's positive form — read-only — rides the same
    /// effective state (flag, role defaults, unsupported roles), so a
    /// button reads read-only exactly as Playwright's
    /// `expect(button).not().toBeEditable()` does. Composes with
    /// [`Self::not`] for the inverse (`not().to_be_readonly()`).
    pub fn to_be_readonly(self) -> Result<(), CoreError> {
        self.run(vec![Check::ReadOnly], "read-only")
    }

    pub fn to_have_text(self, text: impl Into<guiwright_core::TextMatch>) -> Result<(), CoreError> {
        self.run(vec![Check::HasText(text.into())], "text")
    }

    pub fn to_have_value(
        self,
        value: impl Into<guiwright_core::TextMatch>,
    ) -> Result<(), CoreError> {
        self.run(vec![Check::HasText(value.into())], "value")
    }

    /// `expect(locator).toBeEmpty()` (§16 assertions row, m28's
    /// honest-list row): the label/value composite — the node's own
    /// label *and* value must both read absent-or-empty, the same node
    /// reads the `HasText` check makes (never a subtree walk — the
    /// m29/m31 reads' honest node-level scope). The mismatch is waitable
    /// (text arrives with the node's restatement, Playwright parity),
    /// and the timeout error names the assertion, the locator and the
    /// facts the last evaluation found. Composes with [`Self::not`].
    pub fn to_be_empty(self) -> Result<(), CoreError> {
        self.run(vec![Check::Empty], "empty")
    }

    /// `expect(locator).toHaveRole(role)` (§16 assertions row, M38): the
    /// identity family's role row — the node's AccessKit role equals the
    /// wanted role. The mismatch is waitable (a re-render can restate the
    /// role, Playwright parity), the timeout error names the assertion,
    /// the locator and the role the last evaluation found. Composes with
    /// [`Self::not`].
    pub fn to_have_role(self, role: accesskit::Role) -> Result<(), CoreError> {
        self.run(vec![Check::Role(role)], "role")
    }

    /// `expect(locator).toHaveAccessibleName(name)` (§16 assertions row,
    /// M38): the identity family's name row — the node's accessible name
    /// (`label()`) matches, deliberately narrower than [`Self::to_have_text`]
    /// (label-or-value): a text input's *value* never satisfies a name
    /// assertion. The mismatch is waitable; a missing name stays Pending
    /// (labels arrive with the node's restatement). Composes with
    /// [`Self::not`].
    pub fn to_have_accessible_name(
        self,
        name: impl Into<guiwright_core::TextMatch>,
    ) -> Result<(), CoreError> {
        self.run(vec![Check::Name(name.into())], "accessible name")
    }

    /// `expect(locator).toHaveAccessibleDescription(description)` (§16
    /// assertions row, M38): the identity family's description row — the
    /// node's accessible description (`description()`) matches. The
    /// mismatch is waitable; a missing description stays Pending
    /// (descriptions arrive with the node's restatement). Composes with
    /// [`Self::not`].
    pub fn to_have_accessible_description(
        self,
        description: impl Into<guiwright_core::TextMatch>,
    ) -> Result<(), CoreError> {
        self.run(
            vec![Check::Description(description.into())],
            "accessible description",
        )
    }

    /// `expect(locator).toHaveCount(count)` — the selector-level assertion
    /// (M22): the match-set size, strict mode never consulted. The
    /// mismatch is waitable (nodes stream in and out, Playwright parity);
    /// the timeout error keeps the count waiter's own
    /// `count N — {selector} (found M)` header (the `run` rewrite is for
    /// the check-list waiter, whose description is selector-first).
    /// Under `not()` (M24) the decorator inverts the waiter and the
    /// timeout header reads `not (count N — {selector})`.
    pub fn to_have_count(self, expected: usize) -> Result<(), CoreError> {
        self.run_count(CountMatch::Exact(expected))
    }

    /// `expect(locator).to_have_count_greater_than(min)` (M25): the M22
    /// record's reserved widening — satisfied while *more* than `min`
    /// nodes match, the mismatch waitable, the timeout header naming
    /// the comparator and the found count.
    pub fn to_have_count_greater_than(self, min: usize) -> Result<(), CoreError> {
        self.run_count(CountMatch::GreaterThan(min))
    }

    /// `expect(locator).to_have_count_less_than(max)` (M25): the mirror
    /// comparator — satisfied while *fewer* than `max` nodes match,
    /// same waiter, same error shape.
    pub fn to_have_count_less_than(self, max: usize) -> Result<(), CoreError> {
        self.run_count(CountMatch::LessThan(max))
    }

    /// `expect(locator).to_have_count_at_least(min)` (m25's honest-list
    /// widening): the reserved inclusive lower bound — satisfied while
    /// `min` *or more* nodes match, the bound itself included, same
    /// waiter, same error shape (`count >= 99 — …`).
    pub fn to_have_count_at_least(self, min: usize) -> Result<(), CoreError> {
        self.run_count(CountMatch::AtLeast(min))
    }

    /// `expect(locator).to_have_count_at_most(max)` (m25's honest-list
    /// widening): the reserved inclusive upper bound — satisfied while
    /// `max` *or fewer* nodes match, the bound itself included, same
    /// waiter, same error shape (`count <= 3 — …`).
    pub fn to_have_count_at_most(self, max: usize) -> Result<(), CoreError> {
        self.run_count(CountMatch::AtMost(max))
    }

    /// `expect(locator).to_have_count_between(min, max)` (m25's
    /// honest-list widening, the range shape the same honest list names
    /// beside the inclusive pair): satisfied while `min` *through* `max`
    /// nodes match, both ends inclusive, same waiter, same error shape
    /// (`count 3..=5 — …`).
    pub fn to_have_count_between(self, min: usize, max: usize) -> Result<(), CoreError> {
        self.run_count(CountMatch::Between { min, max })
    }

    /// The shared count path (M22 exact + M25 comparators): the window
    /// scope resolves at act time (the M17 discipline), the comparator
    /// rides the zero-polling loop, the decorator wrapping under
    /// `not()`.
    fn run_count(self, comparison: CountMatch) -> Result<(), CoreError> {
        let deadline = Instant::now() + self.timeout;
        let scope = match &self.window {
            None => None,
            Some(handle) => self.session.window_scope(handle)?,
        };
        self.session.set_resolve_scope(scope);
        let result = if self.negated {
            self.session
                .wait_not_count_match(&self.selector, comparison, deadline)
        } else {
            self.session
                .wait_count_match(&self.selector, comparison, deadline)
        };
        self.session.clear_resolve_scope();
        result
    }
}

/// Crop a presented frame to a window subtree's bounds rect (the §10
/// element-crop rule at window width): the rect clamps to the frame, an
/// empty/degenerate intersection answers `None` (the caller's counted
/// skip), and the crop is its own `Arc` so the writer thread owns the
/// bytes the moment the session hands them over (§15.4). Returns the
/// crop's `(width, height, rgba, digest)` — the digest is the crop's own
/// §10 strided-sample hash (FNV-1a 64 over every 8th row's first 64
/// bytes per row), because the adapter's whole-frame stamp cannot vouch
/// for a sub-rect.
fn crop_to_rect(
    frame: &crate::adapter::FrameRef,
    rect: accesskit::Rect,
) -> Option<(u32, u32, std::sync::Arc<[u8]>, u64)> {
    let (width, height) = frame.size;
    let clamp = |v: f64, max: u32| -> u32 {
        let rounded = v.round().clamp(0.0, f64::from(max)) as i64;
        u32::try_from(rounded).unwrap_or(max)
    };
    let x0 = clamp(rect.x0, width);
    let y0 = clamp(rect.y0, height);
    let x1 = clamp(rect.x1, width);
    let y1 = clamp(rect.y1, height);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let pixels = frame.pixels.as_ref()?;
    let stride = usize::try_from(width).ok()? * 4;
    let crop_w = usize::try_from(x1 - x0).ok()?;
    let crop_h = usize::try_from(y1 - y0).ok()?;
    let mut out = Vec::with_capacity(crop_w * crop_h * 4);
    for y in y0..y1 {
        let row = usize::try_from(y).ok()? * stride + usize::try_from(x0).ok()? * 4;
        let end = row + crop_w * 4;
        out.extend_from_slice(&pixels[row..end]);
    }
    let digest = strided_digest(&out, crop_w);
    Some((
        u32::try_from(crop_w).ok()?,
        u32::try_from(crop_h).ok()?,
        std::sync::Arc::from(out.into_boxed_slice()),
        digest,
    ))
}

/// The §10 strided-sample digest for crops (FNV-1a 64): samples every
/// 8th row of the crop, 64 bytes per row — cheap enough for the per-frame
/// hot path, discriminating enough that any change inside the window's
/// rect moves the digest (the property the crop dedup leans on).
fn strided_digest(rgba: &[u8], crop_width: usize) -> u64 {
    let stride = crop_width * 4;
    let row_bytes = 64.min(stride);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut row = 0usize;
    while row * stride < rgba.len() {
        for byte in &rgba[row * stride..row * stride + row_bytes] {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        row += 8;
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::MockAdapter;
    use guiwright_core::test_util::Fixture;

    fn save_selector() -> Selector {
        Selector::role_named(accesskit::Role::Button, "Save")
    }

    /// A settled mock with two presented frames (stability baseline +
    /// confirmation), mirroring what a real adapter streams while idle.
    fn settled_session(fixture: &Fixture) -> Session<MockAdapter> {
        let mut adapter = MockAdapter::with_fixture(fixture);
        adapter.push_frame(1);
        adapter.push_frame(1);
        let mut session = Session::new(adapter);
        session.settle(Instant::now() + Duration::from_secs(1));
        session
    }

    #[test]
    fn click_performs_actionability_then_act() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        let outcome = session.click(&save_selector()).expect("click");
        assert_eq!(outcome.detail, "clicked");
        let actions = session.adapter().actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].1, SemAction::Click);
        assert_eq!(actions[0].0, fixture.save_button, "acts on the Save node");
    }

    #[test]
    fn click_waits_for_late_appearing_button() {
        let fixture = Fixture::buttons();
        let mut adapter = MockAdapter::with_fixture(&fixture);
        adapter.push_update(fixture.add_button_update("Export"));
        adapter.push_frame(1);
        adapter.push_frame(1);
        let mut session = Session::new(adapter);
        let outcome = session
            .click(&Selector::role_named(accesskit::Role::Button, "Export"))
            .expect("export clicked after it appeared");
        assert_eq!(outcome.detail, "clicked");
    }

    #[test]
    fn click_on_disabled_times_out() {
        let fixture = Fixture::buttons();
        let mut adapter = MockAdapter::with_fixture(&fixture);
        adapter.push_frame(1);
        adapter.push_frame(1);
        let mut session = Session::new(adapter);
        let err = session
            .perform_action(
                &Selector::role_named(accesskit::Role::Button, "Confirm"),
                SemAction::Click,
                &ActionOpts {
                    timeout: Duration::from_millis(200),
                    force: false,
                },
            )
            .expect_err("disabled button cannot be clicked");
        assert!(
            matches!(err, CoreError::Timeout { timeout, .. } if timeout >= Duration::from_millis(199)),
            "{err}"
        );
        assert!(
            session.adapter().actions().is_empty(),
            "no action must reach the adapter"
        );
    }

    #[test]
    fn force_skips_stability_but_not_enabled() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        session
            .perform_action(
                &save_selector(),
                SemAction::Click,
                &ActionOpts {
                    timeout: Duration::from_secs(2),
                    force: true,
                },
            )
            .expect("force click skips stability");
    }

    #[test]
    fn assertions_run_on_session() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        session
            .expect(save_selector())
            .to_be_visible()
            .expect("save visible");
        session
            .expect(Selector::role_named(accesskit::Role::Button, "Confirm"))
            .to_be_disabled()
            .expect("confirm disabled");
        session
            .expect(Selector::role(accesskit::Role::TextInput))
            .to_have_value("ada@example.dev")
            .expect("email value");
        session
            .expect(Selector::role_named(accesskit::Role::Button, "Ghost"))
            .to_be_hidden()
            .expect("ghost hidden");
    }

    #[test]
    fn checked_assertions_run_on_session() {
        let fixture = Fixture::with_checkboxes();
        let mut session = settled_session(&fixture);
        session
            .expect(Selector::role_named(
                accesskit::Role::CheckBox,
                "Notifications",
            ))
            .to_be_checked()
            .expect("notifications checked");
        session
            .expect(Selector::role_named(accesskit::Role::CheckBox, "Dark mode"))
            .to_be_unchecked()
            .expect("dark mode unchecked");
        session
            .expect(Selector::role_named(
                accesskit::Role::CheckBox,
                "Partially installed",
            ))
            .to_be_checked_mixed()
            .expect("partially installed mixed");
    }

    // --- The count surface (§16 assertions row, M22) ----------------------

    #[test]
    fn wait_count_completes_on_the_match_set() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        let selector = Selector::role(accesskit::Role::Button);
        session
            .wait_count(&selector, 4, Instant::now() + Duration::from_secs(1))
            .expect("4 buttons is the fixture's count");
        // Zero is a count too (the non-strict seam — strict mode is never
        // consulted for the set-size assertion).
        session
            .wait_count(
                &Selector::role_named(accesskit::Role::Button, "Ghost"),
                0,
                Instant::now() + Duration::from_secs(1),
            )
            .expect("zero ghosts is a satisfied count");
    }

    #[test]
    fn wait_count_times_out_naming_expected_and_found() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        let err = session
            .wait_count(
                &Selector::role(accesskit::Role::Button),
                99,
                Instant::now() + Duration::from_millis(200),
            )
            .expect_err("99 buttons never arrive");
        let msg = err.to_string();
        assert!(msg.contains("count 99"), "{msg}");
        assert!(msg.contains("found 4"), "{msg}");
    }

    #[test]
    fn expect_builder_carries_the_count_assertion() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        session
            .expect(Selector::role(accesskit::Role::Button))
            .to_have_count(4)
            .expect("the builder surface rides the same loop");
    }

    // --- The negated assertions (§16 assertions row, M24) -----------------

    #[test]
    fn negated_assertions_run_on_session() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        // Absence satisfies not(visible)…
        session
            .expect(Selector::role_named(accesskit::Role::Button, "Ghost"))
            .not()
            .to_be_visible()
            .expect("the ghost is not visible (absent)");
        // …so does the filter-excluded hidden button…
        session
            .expect(Selector::role_named(accesskit::Role::Button, "Invisible"))
            .not()
            .to_be_visible()
            .expect("the hidden button is not visible");
        // …and the disabled button is not enabled.
        session
            .expect(Selector::role_named(accesskit::Role::Button, "Confirm"))
            .not()
            .to_be_enabled()
            .expect("confirm is not enabled (disabled)");
    }

    #[test]
    fn negated_count_runs_on_session() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        session
            .expect(Selector::role(accesskit::Role::Button))
            .not()
            .to_have_count(99)
            .expect("4 buttons is not 99");
    }

    #[test]
    fn a_negated_timeout_names_the_inversion() {
        let fixture = Fixture::buttons();
        // Settled: the fixture is rendered, so Save is visible and the
        // negation must wait for a world that never comes.
        let mut session = settled_session(&fixture);
        let err = session
            .expect(save_selector())
            .with_timeout(Duration::from_millis(200))
            .not()
            .to_be_visible()
            .expect_err("save stays visible");
        let msg = err.to_string();
        assert!(msg.contains("not (visible"), "{msg}");
        assert!(msg.contains("getByRole"), "{msg}");
    }

    #[test]
    fn a_negated_count_timeout_names_the_inverted_count() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        let err = session
            .expect(Selector::role(accesskit::Role::Button))
            .with_timeout(Duration::from_millis(200))
            .not()
            .to_have_count(4)
            .expect_err("the count stays 4");
        let msg = err.to_string();
        assert!(msg.contains("not (count 4"), "{msg}");
        assert!(msg.contains("getByRole"), "{msg}");
    }

    #[test]
    fn strict_mode_still_fails_under_negation_on_session() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        let err = session
            .expect(Selector::role(accesskit::Role::Button))
            .not()
            .to_be_visible()
            .expect_err("four buttons is ambiguous either way");
        assert!(err.to_string().contains("resolved to 4 nodes"), "{err}");
    }

    #[test]
    fn a_non_checkable_role_fails_fast_under_negation() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        let err = session
            .expect(save_selector())
            .not()
            .to_be_checked()
            .expect_err("a button is not checkable either way");
        assert!(err.to_string().contains("no checked state"), "{err}");
    }

    #[test]
    fn negated_assertion_completes_on_a_scripted_removal() {
        let fixture = Fixture::buttons();
        let scripts = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let adapter = MockAdapter::with_fixture(&fixture).with_shared_scripts(scripts.clone());
        let mut session = settled_session_from(adapter);
        // The app removes its Save button 100 ms in — the negated
        // assertion completes on the tree-diff event, never by polling.
        let removal = fixture.remove_save_update();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            scripts.lock().expect("script channel").push(removal);
        });
        session
            .expect(save_selector())
            .not()
            .to_be_visible()
            .expect("the removal lands and the negation holds");
    }

    // --- The count comparators (§16 assertions row, M25) ------------------

    #[test]
    fn count_comparators_run_on_session() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        session
            .expect(Selector::role(accesskit::Role::Button))
            .to_have_count_greater_than(3)
            .expect("4 buttons clear the > 3 bound");
        session
            .expect(Selector::role(accesskit::Role::Button))
            .to_have_count_less_than(5)
            .expect("4 buttons sit below the < 5 bound");
    }

    #[test]
    fn inclusive_count_comparators_run_on_session() {
        // m25's honest-list widening: the bound itself holds on the
        // session loop, same waiter, same shape.
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        session
            .expect(Selector::role(accesskit::Role::Button))
            .to_have_count_at_least(4)
            .expect("4 buttons hold at-least-4 (inclusive)");
        session
            .expect(Selector::role(accesskit::Role::Button))
            .to_have_count_at_most(4)
            .expect("4 buttons hold at-most-4 (inclusive)");
    }

    #[test]
    fn a_comparator_timeout_names_the_comparator_and_the_found_count() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        let err = session
            .expect(Selector::role(accesskit::Role::Button))
            .with_timeout(Duration::from_millis(200))
            .to_have_count_greater_than(99)
            .expect_err("4 buttons never clear > 99");
        let msg = err.to_string();
        assert!(msg.contains("count > 99"), "{msg}");
        assert!(msg.contains("found 4"), "{msg}");
    }

    #[test]
    fn negated_comparators_run_on_session() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        session
            .expect(Selector::role(accesskit::Role::Button))
            .not()
            .to_have_count_greater_than(99)
            .expect("4 buttons do not clear > 99");
        let err = session
            .expect(Selector::role(accesskit::Role::Button))
            .with_timeout(Duration::from_millis(200))
            .not()
            .to_have_count_greater_than(3)
            .expect_err("4 buttons keep clearing > 3");
        assert!(err.to_string().contains("not (count > 3"), "{err}");
    }

    #[test]
    fn a_wrong_checked_state_times_out_naming_the_state() {
        let fixture = Fixture::with_checkboxes();
        let mut session = settled_session(&fixture);
        let err = session
            .expect(Selector::role_named(accesskit::Role::CheckBox, "Dark mode"))
            .with_timeout(Duration::from_millis(200))
            .to_be_checked()
            .expect_err("dark mode is not checked");
        let msg = err.to_string();
        assert!(msg.contains("checked"), "{msg}");
        assert!(msg.contains("Dark mode"), "{msg}");
    }

    #[test]
    fn to_be_checked_completes_when_the_state_flips() {
        let fixture = Fixture::with_checkboxes();
        let scripts = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let adapter = MockAdapter::with_fixture(&fixture).with_shared_scripts(scripts.clone());
        let mut session = settled_session_from(adapter);
        // The app flips the checkbox 100 ms in — the waiter completes on
        // the tree-diff event, never by polling (§15.3).
        let flip = fixture
            .checkbox_toggle_update(
                fixture.unchecked_checkbox.expect("fixture"),
                accesskit::Toggled::True,
            )
            .expect("fixture checkbox");
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            scripts.lock().expect("script channel").push(flip);
        });
        session
            .expect(Selector::role_named(accesskit::Role::CheckBox, "Dark mode"))
            .to_be_checked()
            .expect("the flip arrives and the assertion completes");
    }

    #[test]
    fn a_node_without_a_checked_state_fails_fast() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        // A plain button never exposes a checked state: the wait refuses
        // immediately (fail-fast `Failed`, not a five-second `Timeout`).
        let err = session
            .expect(save_selector())
            .to_be_checked()
            .expect_err("a button is not checkable");
        assert!(err.to_string().contains("no checked state"), "{err}");
    }

    /// `settled_session` for an adapter the test built itself (scripted
    /// channels, personas): same two-frame stability baseline.
    fn settled_session_from(adapter: MockAdapter) -> Session<MockAdapter> {
        let mut adapter = adapter;
        adapter.push_frame(1);
        adapter.push_frame(1);
        let mut session = Session::new(adapter);
        session.settle(Instant::now() + Duration::from_secs(1));
        session
    }

    #[test]
    fn fill_sets_value_through_action() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        session
            .fill(&Selector::role(accesskit::Role::TextInput), "hello@dev")
            .expect("fill");
        let actions = session.adapter().actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(
            actions[0].1,
            SemAction::SetValue {
                text: "hello@dev".into()
            }
        );
    }

    #[test]
    fn settle_drains_scripted_frames() {
        let fixture = Fixture::buttons();
        let mut adapter = MockAdapter::with_fixture(&fixture);
        adapter.push_frame(1);
        adapter.push_frame(1);
        adapter.push_frame(1);
        let mut session = Session::new(adapter);
        let summary = session.settle(Instant::now() + Duration::from_secs(1));
        assert!(summary.quiescent);
        // 3 scripted passes + 1 trailing pass (the pump that discovers
        // quiescence still presents one pass — harness-driven adapters do).
        assert_eq!(summary.frames_presented, 4);
    }

    #[test]
    fn generation_guard_blocks_stale_action() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        let resolved = session
            .tree()
            .resolve(&save_selector())
            .expect("save resolves");
        session
            .adapter_mut()
            .push_update(fixture.remove_save_update());
        session.pump();
        let err = session.tree.check_generation(&resolved).expect_err("stale");
        assert!(matches!(err, CoreError::StaleNode { .. }), "{err}");
    }

    #[test]
    fn strict_mode_violation_surfaces() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        let err = session
            .click(&Selector::role(accesskit::Role::Button))
            .expect_err("four buttons");
        assert!(matches!(err, CoreError::Other(_)), "{err}");
        assert!(err.to_string().contains("resolved to"), "{err}");
    }

    /// Level-2 (M1): an iced-shaped adapter synthesizes an AccessKit
    /// update through `logical_snapshot`; selectors, actionability and
    /// actions must run unchanged, and the adapter-minted `NodeId` routes
    /// back to the adapter (§6.1).
    #[test]
    fn logical_snapshot_resolves_and_routes_actions() {
        let fixture = Fixture::buttons();
        let mut adapter = MockAdapter::bare().as_logical();
        adapter.push_logical(crate::adapter::LogicalTreeDiff {
            adapter: "mock-logical",
            update: fixture.initial_update(),
            removed: vec![],
            test_ids: vec![],
            changed: true,
        });
        adapter.push_frame(1);
        adapter.push_frame(1);
        let mut session = Session::new(adapter);
        session.settle(Instant::now() + Duration::from_secs(1));

        let outcome = session.click(&save_selector()).expect("logical click");
        assert_eq!(outcome.detail, "clicked");
        let actions = session.adapter().actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].1, SemAction::Click);
        assert_eq!(
            actions[0].0, fixture.save_button,
            "the adapter-minted id routes back unchanged"
        );

        // ...and expect() assertions work on the synthesized tree too.
        session
            .expect(Selector::role_named(accesskit::Role::Button, "Confirm"))
            .to_be_disabled()
            .expect("logical tree carries semantics");
    }

    #[test]
    fn clock_fast_forward_reaches_mock() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        session
            .clock_fast_forward(Duration::from_secs(30))
            .expect("mock supports clock");
        assert_eq!(
            session.adapter().virtual_time(),
            Some(Duration::from_secs(30))
        );
    }

    // --- M2: clock service (§14) ---------------------------------------

    #[test]
    fn clock_service_steps_fast_forward_and_ledgers() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        let report = session
            .clock(crate::adapter::ClockCmd::FastForward(Duration::from_secs(
                1,
            )))
            .expect("stepped fast forward");
        // 1 s at 60 Hz = 60 steps.
        assert_eq!(report.steps, 60);
        assert_eq!(report.state.virtual_time, Some(Duration::from_secs(1)));
        // Every step is a ledger row with cumulative virtual time.
        let ledger = session.clock_ledger();
        assert_eq!(ledger.len(), 60);
        let last = ledger.last().expect("ledger");
        assert_eq!(last.virtual_time_us, 1_000_000);
        assert_eq!(last.command, LedgerCommand::FastForward);
    }

    #[test]
    fn clock_install_pause_resume_and_run_for_gate() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        let report = session
            .clock(crate::adapter::ClockCmd::InstallVirtual)
            .expect("install");
        assert_eq!(report.state.virtual_time, Some(Duration::ZERO));

        let report = session
            .clock(crate::adapter::ClockCmd::Pause)
            .expect("pause");
        assert!(report.state.paused);

        let err = session
            .clock(crate::adapter::ClockCmd::RunFor(Duration::from_millis(100)))
            .expect_err("paused clock refuses real-time pacing");
        assert!(err.to_string().contains("paused"), "{err}");

        // Virtual jumps stay allowed while paused (determinism, §14).
        session
            .clock(crate::adapter::ClockCmd::FastForward(
                Duration::from_millis(50),
            ))
            .expect("virtual jump while paused");

        let report = session
            .clock(crate::adapter::ClockCmd::Resume)
            .expect("resume");
        assert!(!report.state.paused);
        session
            .clock(crate::adapter::ClockCmd::RunFor(Duration::from_millis(100)))
            .expect("run_for works after resume");
    }

    #[test]
    fn clock_set_time_is_absolute() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        let report = session
            .clock(crate::adapter::ClockCmd::SetTime(Duration::from_secs(120)))
            .expect("set time");
        assert_eq!(report.state.virtual_time, Some(Duration::from_secs(120)));
        let probed = session
            .clock(crate::adapter::ClockCmd::Probe)
            .expect("probe");
        assert_eq!(probed.state, report.state);
        assert_eq!(probed.steps, 0, "probe applies no steps");
    }

    // --- M2: state seams (§14 mock domain) ------------------------------

    #[derive(Debug, Default)]
    struct AppDb {
        rows: usize,
        fixture: Option<String>,
    }

    fn app_seams() -> SeamRegistry {
        let mut reg = SeamRegistry::new();
        reg.register("reset_state", |ctx, scope| {
            let db = ctx
                .downcast_mut::<AppDb>()
                .ok_or("wrong runner context type")?;
            db.rows = 0;
            db.fixture = Some(scope.to_string());
            Ok(format!("db reset to {scope}"))
        });
        reg.register("seed_users", |ctx, scope| {
            let db = ctx
                .downcast_mut::<AppDb>()
                .ok_or("wrong runner context type")?;
            db.rows = 3;
            db.fixture = Some(scope.to_string());
            Ok("3 users seeded".into())
        });
        reg
    }

    fn seam_session() -> Session<crate::mock::MockAdapter> {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        session.register_seams(&app_seams());
        session
    }

    fn seam_session_with_state() -> Session<crate::mock::MockAdapter> {
        let fixture = Fixture::buttons();
        let mut adapter = crate::mock::MockAdapter::with_fixture(&fixture);
        adapter.push_frame(1);
        adapter.push_frame(1);
        adapter = adapter.with_state(AppDb {
            rows: 42,
            fixture: None,
        });
        let mut session = Session::new(adapter);
        session.settle(Instant::now() + Duration::from_secs(1));
        session.register_seams(&app_seams());
        session
    }

    #[test]
    fn seam_writes_the_runner_context_via_run_in() {
        let mut session = seam_session_with_state();
        let detail = session.reset_state("seed-42").expect("reset seam");
        assert_eq!(detail, "db reset to seed-42");
        let db = session
            .adapter()
            .state::<AppDb>()
            .expect("runner context preserved");
        assert_eq!(db.rows, 0, "the seam reset the app state");
        assert_eq!(db.fixture.as_deref(), Some("seed-42"));
    }

    #[test]
    fn seam_scope_is_passed_through() {
        let mut session = seam_session_with_state();
        let detail = session.run_seam("seed_users", "smoke").expect("seed");
        assert_eq!(detail, "3 users seeded");
        let db = session.adapter().state::<AppDb>().expect("context");
        assert_eq!(db.rows, 3);
        assert_eq!(db.fixture.as_deref(), Some("smoke"));
    }

    #[test]
    fn canned_override_wins_over_the_real_hook() {
        let mut session = seam_session_with_state();
        session.set_seam_response("reset_state", Some("canned-ok".into()));
        let detail = session.reset_state("seed-42").expect("override");
        assert_eq!(detail, "canned-ok");
        // The real hook never ran — state untouched.
        let db = session.adapter().state::<AppDb>().expect("context");
        assert_eq!(db.rows, 42);
        // Clear restores the real hook.
        session.clear_seam("reset_state");
        let detail = session.reset_state("seed-42").expect("real hook");
        assert_eq!(detail, "db reset to seed-42");
    }

    #[test]
    fn unknown_seam_is_a_clean_error() {
        let mut session = seam_session();
        let err = session
            .run_seam("missing", "")
            .expect_err("unregistered seam");
        assert!(err.to_string().contains("no seam registered"), "{err}");
        assert!(err.to_string().contains("reset_state"), "names what exists");
    }

    #[test]
    fn reset_seam_is_configurable() {
        let mut session = seam_session_with_state();
        session.with_reset_seam("seed_users");
        let detail = session.reset_state("baseline").expect("seeds");
        assert_eq!(detail, "3 users seeded");
        assert_eq!(session.seam_ids(), vec!["reset_state", "seed_users"]);
    }

    // --- Video service (§10, M3) ------------------------------------------

    fn pixel_adapter() -> MockAdapter {
        MockAdapter::with_fixture(&Fixture::buttons()).with_frame_pixels(
            16,
            8,
            vec![96; 16 * 8 * 4],
        )
    }

    #[test]
    fn video_records_presented_frames_and_dedups_static_spans() {
        let mut session = Session::new(pixel_adapter());
        session.settle(Instant::now() + Duration::from_secs(1));
        let dir = tempfile::tempdir().expect("tmpdir");
        session.video_start_in(dir.path(), 25).expect("start");
        assert!(session.recording());

        // Two distinct frames + one static span land during the window;
        // the final stop pump presents one more (queue-empty hash 0).
        session.adapter_mut().push_frame(0xA1);
        session.pump();
        session.adapter_mut().push_frame(0xA1);
        session.pump();
        session.adapter_mut().push_frame(0xB2);
        session.pump();

        let summary = session.video_stop().expect("stop");
        assert!(!session.recording());
        assert_eq!(
            summary.frames, 3,
            "0xA1 + 0xB2 + the final pump frame (hash 0)"
        );
        assert_eq!(summary.dropped, 1, "the static span collapsed");
        assert!(
            summary.path.exists(),
            "finalized artifact exists at {}",
            summary.path.display()
        );
    }

    #[test]
    fn video_requires_the_pixel_capability_row() {
        let mut session = Session::new(MockAdapter::with_fixture(&Fixture::buttons()));
        let dir = tempfile::tempdir().expect("tmpdir");
        let err = session
            .video_start_in(dir.path(), 25)
            .expect_err("no pixel capability");
        assert!(
            matches!(err, CoreError::Unsupported(_)),
            "clean §6.2 error: {err}"
        );
    }

    #[test]
    fn double_video_start_is_rejected_and_stop_without_start_too() {
        let mut session = Session::new(pixel_adapter());
        session.settle(Instant::now() + Duration::from_secs(1));
        let dir = tempfile::tempdir().expect("tmpdir");
        session.video_start_in(dir.path(), 25).expect("first start");
        let err = session
            .video_start_in(dir.path(), 25)
            .expect_err("second start");
        assert!(err.to_string().contains("already running"), "{err}");
        session.video_stop().expect("stop");
        let err = session.video_stop().expect_err("second stop");
        assert!(err.to_string().contains("no video recording"), "{err}");
    }

    // --- The hit-test read (§8.3's mechanism as a public read, M32) -------

    #[test]
    fn hit_test_answers_the_node_under_the_point() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        let resolved = session
            .hit_test(76.0, 32.0)
            .expect("the read is total")
            .expect("the save button sits under the point");
        let NodeKey::AccessKit { node, .. } = resolved.key else {
            panic!("accesskit fixture keys");
        };
        assert_eq!(node, fixture.save_button);
        assert_eq!(resolved.generation, 0);
        assert!(resolved.bounds.is_some(), "the bounds ride the read");
    }

    #[test]
    fn hit_test_miss_reads_none() {
        let fixture = Fixture::buttons();
        let mut session = settled_session(&fixture);
        // Empty space is a valid answer — the read is total, never an
        // error (the set read's totality rule, one point instead of a set).
        assert!(session.hit_test(400.0, 220.0).expect("total").is_none());
    }
}
