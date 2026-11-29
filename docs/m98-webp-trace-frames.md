# M98 — The §10 webp-lossless trace-frame pipeline (the codec the `frame_codec` tag named)

**Status:** implemented, green end to end. The reconciliation's `missing`
verdict paid: the architecture doc's §10 output row says "Output: PNG
(lossless) or WebP-lossless for trace frames", and the repo shipped
exactly one arm — every archive encoded `frames/<seq>.png` and stamped
`meta.frame_codec: "png"` (a hardcoded literal, `recorder.rs`), while
the trace schema's own module docs recorded the deferral ("the webp
pipeline is a drop-in behind that tag"). No earlier record scoped the
webp arm out: the M1-era schema note framed it as a pending drop-in,
no honest list claimed it, and no consumer ever flipped the tag —
because no surface could. The gap was asymmetric by surface: the
archive's own `frame_codec` tag existed precisely "so the viewer can
route", but the recorder never offered a second codec, the session and
kit trace starts hardcoded png bytes, and the viewer's archive reader
parsed `frames/` rows with a hardcoded `.png` suffix — a webp-tagged
archive would have opened with an empty frame set.

---

## 1. Why now

The reconciliation table (plan ↔ code ↔ history) surfaced the §10 webp
arm as the earliest unclaimed plan item with its seam already in place:
the schema carries the tag (`TraceMeta::frame_codec`), the codec stack
lives in `guiwright-shot` (the §5.2 screenshot stack, PNG since M1),
and every dependency it names exists in code — the recorder's
hash-dedup frame feed, the session's whole-frame readback (m97's archive
tap), the viewer's `frames/` reader, and the `image` crate's pure-Rust
lossless WebP encoder (no libwebp, no C toolchain; the crate was already
in the lock graph transitively). The §12 ghost-input replay (paid in
this same delivery as the next milestone) and the m88 mmap-borrow
follow-up (gated on the workspace's `unsafe` forbid) were the other
candidates; the webp arm is the one whose plan line, seam and
dependencies were all already shipped.

## 2. Design: the tag routes everything, the default stays png

Three decisions carry the milestone:

* **One seam, three consumers.** `guiwright-shot::codec::FrameCodec`
  (`Png | Webp`) names the tag (`"png"` / `"webp"`), the archive member
  extension and the encode/decode dispatch; `encode_webp`/`decode_webp`
  ride the `image` crate's pure-Rust lossless codec. The recorder's
  `TraceOptions::frame_codec` (default **Png**) stamps
  `meta.frame_codec`, names `frames/<seq>.<extension>` in the zip
  writer, and answers `TraceRecorder::frame_codec()` so the session's
  archive tap encodes through the same codec the writer names — one
  source of truth, never a session-side guess. The viewer's archive
  reader folds the tag to the suffix it accepts (`frame_extension`),
  with an unparseable tag reading as png — the only codec pre-tag
  archives ever carried. The viewer keeps the fold local (a two-arm
  string match) rather than depending on the shot crate: reading an
  archive must not pull the codec stack.
* **The screenshots stay PNG; only the archive feed routes.** §10's
  baseline/bless flow and the element/window screenshot paths keep
  `encode_frame_png` (renderer-suffixed `.png` baselines, the diff
  flow's byte-stable shape). The codec dispatch is a parameter on the
  session's `encode_frame`, used by the m97 archive tap; §10's webp row
  is about *trace frames*, and the record keeps that scope.
* **The knob rides the environment the dir knob rides.**
  `GUIWRIGHT_TRACE_CODEC=webp` flips the session default (the driver's
  `trace_start_in` and the kit's trace starts read
  `FrameCodec::from_env`); the typed control is
  `TraceOptions::with_frame_codec`. An unparseable value keeps png — a
  typo'd env var never silently changes the archive's shape. The wire
  does not move: the m97 `TraceOptsV1` carries the client-owned
  `test`/`dir` subset, the codec is session config, and a schema change
  would need a consumer the plan does not name (the append-only
  discipline).

## 3. Surface

- `crates/guiwright-shot/src/codec.rs` — `FrameCodec` (`tag`,
  `extension`, `from_tag`, `from_env`, `encode`, `decode`),
  `encode_webp`/`decode_webp` (the `image` pure-Rust lossless codec;
  decode asserts RGBA8 and names anything else), `ShotError::Webp`.
- `crates/guiwright-shot/Cargo.toml` — `image` `0.25`, default features
  off, `webp` feature only.
- `crates/guiwright-trace/src/recorder.rs` — `TraceOptions::frame_codec`
  + `with_frame_codec`, the writer's tag stamp + `frames/<seq>.<ext>`
  naming, `TraceRecorder::frame_codec()`; the schema module docs now
  name the shipped seam.
- `crates/guiwright-driver/src/session.rs` — the archive tap encodes
  through the recorder's codec (`encode_frame(f, None, codec)`); the
  env knob rides `trace_start_in`.
- `crates/guiwright-kit/src/app.rs` — the kit trace starts honor the
  same env knob.
- `crates/guiwright-viewer/src/archive.rs` — the tag-routed frame read
  (+ the local `frame_extension` fold); `frames_png_keys`/`frame_png`
  renamed to `frames_keys`/`frame_payload` (any codec), the timeline's
  `has_png` → `has_frame` and the payload key with it.
- `crates/guiwright-bench` — the `trace_frame_webp_encode` row (§15.7):
  one 1280×800 frame through the lossless-webp arm, canonical + in-crate
  budget copies in lockstep.
- `crates/guiwright-trace/examples/frame_codec.rs` — the consumer demo
  (`cargo run -p guiwright-trace --example frame_codec`): one session
  recorded twice, the meta tags, member names and sizes printed beside
  each other.
- `docs/architecture.md` — the §10 shipped note, the §15.7 row count.
- `README.md` — the M98 status row, the records range.

## 4. Tests

- `cargo test -p guiwright-shot --lib` — the webp lossless round-trip
  (encode → decode → identical RGBA, re-encode byte-stable), the
  garbage-is-an-error pin, the tag/extension table.
- `cargo test -p guiwright-trace --lib` —
  `a_webp_frame_codec_names_and_stamps_the_archive` (the §10 pin:
  `frames/1.webp` present, no `.png` leak, `meta.frame_codec == "webp"`,
  dedup intact, stored bytes decode back lossless) and
  `the_default_frame_codec_stays_png`.
- `cargo test -p guiwright-viewer` — `a_webp_tagged_archive_routes_its_frames`
  (a webp-tagged archive's rows join the timeline ticks and decode back
  through the tag) beside the untouched png pipeline pins.
- `cargo test -p guiwright-driver --lib` — the archive tap compiles
  through the codec dispatch; the wire trace conversation pins
  (`wire_client_trace`) unchanged.
- Red→green recorded: the acceptance tests failed to compile against the
  unextended surfaces (`no field frame_codec` / `no method encode_webp` /
  `frames_keys not found` — the m86 record's compile-red shape), passed
  after the seam landed. The viewer's suffix fold first shipped with a
  dot-less suffix and read `frames/1.` — the e2e pins caught it (`both
  webp frames: {} ≠ {1, 2}`), the suffix composes the dot, green.
- No §15.1 design row moves; the canonical table gains the webp encode
  row (§15.7's per-milestone cadence), bound and executed in
  `check_budgets`.

## 5. Remaining gaps (honest list)

- The gwvideo/v1 video writer still encodes PNG sequences only
  (`EncoderChoice::PngSequence`): §10's webp row names *trace frames*;
  a webp video track would re-open the webm/EBML container rules — no
  consumer asks.
- The viewer does not embed frame rasters in the HTML (the timeline
  rides the frame *keys*, as before); a webp-tagged archive renders
  exactly like a png one. An `<img>` frame preview would re-open the
  payload-size budget the M2-era viewer deliberately skips.
- `GUIWRIGHT_TRACE_CODEC` is session-side config; the m97 wire opts
  (`test`/`dir`) do not carry a codec field — a remote client cannot
  flip the codec per request (the append-only discipline: the plan names
  no such consumer).
