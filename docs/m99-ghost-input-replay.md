# M99 — The §12 input replay overlay: the ghost cursor/keys (the viewer bullet's data half)

**Status:** implemented, green end to end. The reconciliation's
`missing` verdict paid: the architecture doc's §12 viewer bullet names
"input replay overlay (ghost cursor/keys)" in the same breath as the
scrubber, the tree inspector and the log view — the other three shipped
with the M2-era viewer, the ghost replay never did. The shipped shape
was honestly recorded in the viewer's own module docs ("M2 shape: the
scrubber + tree inspector + event/log views + clock"): the events panel
lists input rows as *prose* (`click @ (12, 8)`), and the only spatial
layer the HTML drew was the §13 deep-inspect badge replay — nobody's
cursor ever moved. No record scoped the ghost out; the §12 WASM aside
(the m97 record's stale/vision verdict) is a different sentence.

---

## 1. Why now

The reconciliation table (plan ↔ code ↔ history) surfaced the ghost
replay as the remaining unclaimed §12 viewer sentence — and its
dependency chain was the deciding evidence: the facts' producer did not
exist (the archive's `events.ndjson` rows carried a human `detail`
string only, no structured pointer/key facts — a ghost cannot parse
prose), but every other input was already shipped: the driver's
gesture synthesis (`synthesize` under the §9 pacing tables) and raw
input batches carry exactly the coordinates and key names the ghost
draws; the m97 wire trace gave any door the archive; the viewer's
overlay SVG already renders a spatial layer against the payload canvas
(the §13 replay) with the escape-HTML/empty-state plumbing the ghost
needs. The m88 mmap-borrow and the WASM viewer stay in their recorded
blocks (the `unsafe` forbid; the vision verdict).

## 2. Design: facts as data, the ghost as the view

Three decisions carry the milestone:

* **The facts are schema, not prose.** `TraceEvent` gains optional
  `pointer: Option<PointerFact> { x, y, pressed }` and
  `key: Option<KeyFact> { key }` fields — `serde(default)` +
  `skip_serializing_if` keep pre-facts archives byte-identical to read
  (forward/backward compatible in both directions, the §12
  "versioned & forward-compatible" rule) and keep the plain
  `event()` rows' line shape unchanged (pinned). The recorder's
  `input_event(frame, kind, detail, pointer, key)` is the only producer;
  `event()` delegates with `None`s. The viewer's `ArchiveEvent` mirrors
  the same optional fields — one JSON shape, both sides.
* **One row per input event, tapped where the batch is real.** The
  session's `perform_gesture` records the *synthesized* batch (a
  click's move/down/up is the pointer path the ghost draws, the drag's
  ratchet is the trail) as `gesture` rows; `send_input` records the raw
  batch as `input` rows — both on the applied frame, after the
  rendezvous pump confirms the batch (a failed gesture records nothing,
  the codegen rule). The kit's embedded path rides the same session
  methods, so every surface (kit, REPL, codegen sessions, remote
  clients) replays. Coordinates are the §9 logical px the driver
  carried; the canvas scale multiplies them into the payload canvas'
  physical space (`meta.scale`, `1.0` on live captures).
* **The ghost is the SVG layer the §13 replay already draws.** The
  payload ships flat `pointers`/`keys` rows (frame, x, y, pressed /
  frame, key) and the template renders client-side: the last pointer ≤
  the tick is the cursor ring, the previous ~14 positions the dashed
  trail, the pressed flag a filled inner ring, the last key a keycap
  beside the cursor — and the honest `(no input replay facts)` empty
  state when a session recorded no input (the §13 empty-state rule).
  No new budget row (the m54-family rule): the facts ride the existing
  event rows and the ghost renders in the page the
  `viewer_timeline_replay` row already measures.

## 3. Surface

- `crates/guiwright-trace/src/schema.rs` — `TraceEvent.pointer`/`.key`
  + `PointerFact`/`KeyFact`; the recorder's `input_event`
  (`crates/guiwright-trace/src/recorder.rs`).
- `crates/guiwright-driver/src/session.rs` — `input_facts` (the core
  `InputEvent` → fact/detail fold) + the `perform_gesture`/`send_input`
  taps.
- `crates/guiwright-driver/tests/input_replay_facts.rs` — the wire
  conversation: a click's pointer path (the pressed flags naming the
  down/up halves) and a press's key fact, over the in-process door.
- `crates/guiwright-viewer/src/{archive,timeline,html}.rs` — the
  `ArchiveEvent` fact mirror, the payload's `pointers`/`keys`/`scale`
  rows, the ghost layer (CSS + `ghostAt` + the SVG shapes), the honest
  empty state.
- `crates/guiwright-viewer/examples/ghost_replay.rs` — the consumer
  demo (`cargo run -p guiwright-viewer --example ghost_replay`): a
  pointer path + click + keyboard beat recorded into an archive and
  rendered to the self-contained HTML.
- `docs/architecture.md` — the §12 shipped note; `README.md` — the M99
  status row, the records range.

## 4. Tests

- `cargo test -p guiwright-trace --lib` —
  `input_facts_ride_the_event_line` (the pointer/key facts on the
  ndjson line, no invented keys), `plain_events_carry_no_fact_keys`
  (the pre-facts line shape byte-stable),
  `a_pre_facts_event_line_still_parses` (forward compatibility).
- `cargo test -p guiwright-driver --test input_replay_facts` — 2/2: the
  click's synthesized facts (≥3 rows at the click point, the pressed
  flags covering down and up) and the key fact, over the in-process
  door. Red→green recorded: the tests failed to compile against the
  fact-less schema (`no field pointer` / `no method input_event` — the
  m86 compile-red shape), passed after the seam landed.
- `cargo test -p guiwright-viewer` —
  `the_ghost_input_replay_rides_the_payload_and_html` (the payload
  ships `pointers`/`keys`, the HTML renders the ghost layer + the
  keycap) beside the untouched scrubber/overlay/live pins (22 lib + 7
  e2e + 7 live).
- No budget row (the m54-family rule): the facts ride the existing
  event rows; the ghost renders in the already-measured page.

## 5. Remaining gaps (honest list)

- Wheel facts ride as prose only (`wheel (dx, dy)`): the ghost draws
  cursors and keys; a wheel glyph would need its own fact shape — no
  consumer asks.
- The trail is capped at the last ~14 pointer positions (the
  dashed-trail reading; the full path stays in the payload rows) — a
  configurable length is a knob nobody asked for.
- The live feed replays facts only when the session's events carry them
  (the M18 feed mirrors `ArchiveEvent` verbatim): archives recorded by
  pre-m99 drivers show the honest empty state — the ghost never
  invents.
