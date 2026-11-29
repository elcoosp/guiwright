//! The self-contained `trace.html` emitter (§12 "self-contained
//! trace.html: timeline scrubber (frames), tree inspector at any point,
//! input replay overlay, log view, protocol calls").
//!
//! M2 shape: the scrubber + tree inspector + event/log views + clock
//! (m99 added the bullet's ghost half: the input replay overlay draws
//! the recorded pointer path + keys in the §13 SVG layer)
//! ledger in **one HTML file** — the timeline payload rides an embedded
//! JSON blob, the UI is vanilla JS, there are no external assets and no
//! server. The WASM viewer (§12's full vision) consumes the same
//! timeline model; the archive reader is the shared substrate.

use crate::archive::TraceArchive;
use crate::live::LiveTimeline;
use crate::timeline::Timeline;

/// One embedded snapshot payload row.
#[derive(serde::Serialize)]
struct NodeRow<'a> {
    id: u64,
    parent: Option<u64>,
    role: &'a str,
    label: Option<&'a str>,
    value: Option<&'a str>,
    bounds: Option<[f64; 4]>,
}

/// One embedded deep-inspect overlay badge (the replayed §13 plan's
/// caption pinned to its center point, `overlay::replay_plan`).
#[derive(serde::Serialize)]
struct OverlayBadgeRow {
    text: String,
    at: [f64; 2],
}

/// One snapshot's replayed overlay layer: badge geometry + the outline
/// (the recorded focus) against the payload canvas.
#[derive(serde::Serialize)]
struct OverlayRow {
    frame: u64,
    outline: Option<[f64; 4]>,
    badges: Vec<OverlayBadgeRow>,
}

/// One embedded tick row.
#[derive(serde::Serialize)]
struct TickRow<'a> {
    frame: u64,
    hash: Option<u64>,
    clock: Option<&'a str>,
    has_frame: bool,
    events: Vec<EventRow<'a>>,
}

#[derive(serde::Serialize)]
struct EventRow<'a> {
    seq: u64,
    kind: &'a str,
    detail: &'a str,
}

/// One ghost-replay pointer row (§12 "input replay overlay — ghost
/// cursor/keys"): the recorded pointer position (window-relative logical
/// px, §9) and its pressed state, tagged with the frame it landed on.
#[derive(serde::Serialize)]
struct PointerGhostRow {
    frame: u64,
    x: f64,
    y: f64,
    pressed: bool,
}

/// One ghost-replay key row: the key name and the frame it landed on.
#[derive(serde::Serialize)]
struct KeyGhostRow {
    frame: u64,
    key: String,
}

#[derive(serde::Serialize)]
struct Payload<'a> {
    test: &'a str,
    adapter: &'a str,
    schema: &'a str,
    /// The geometry canvas the overlay layer draws against: the
    /// archive's recorded resolution, or — on live captures, which have
    /// no honest `TraceMeta` (the m18 record's named gap) — the overlay
    /// rows' own extent.
    canvas: [f64; 2],
    /// The canvas' scale factor: the ghost replay's logical pointer
    /// coordinates multiply by it to land in the canvas' physical space.
    scale: f64,
    ticks: Vec<TickRow<'a>>,
    snapshots: Vec<SnapshotRow<'a>>,
    overlays: Vec<OverlayRow>,
    /// The ghost replay's data half (§12): the structured pointer/key
    /// facts the input rows recorded, in seq order.
    pointers: Vec<PointerGhostRow>,
    keys: Vec<KeyGhostRow>,
    logs: Vec<&'a str>,
}

#[derive(serde::Serialize)]
struct SnapshotRow<'a> {
    frame: u64,
    nodes: Vec<NodeRow<'a>>,
}

/// Render the self-contained viewer HTML for an archive + timeline.
pub fn render_html(archive: &TraceArchive, timeline: &Timeline) -> String {
    let payload = build_payload(
        &archive.meta.test,
        &archive.meta.adapter.name,
        &archive.meta.schema,
        Some(archive.meta.resolution),
        f64::from(archive.meta.scale),
        timeline,
        &archive.logs,
    );
    let json = serde_json::to_string(&payload).unwrap_or_else(|_| "{\"ticks\":[]}".into());
    embed_payload(&json)
}

/// Render the self-contained viewer HTML for a **live capture** (§12's
/// follow-on, M23): the same scrubber over everything a
/// [`LiveTimeline`](crate::live::LiveTimeline) has accumulated — one
/// payload builder, so live and archive emit the byte-identical template.
/// The schema stamp reads `gwtrace/v1 (live)`: an honest marker that the
/// payload is a capture point of a running session, not a finished
/// archive.
pub fn render_live_html(live: &LiveTimeline) -> String {
    let timeline = live.timeline();
    let payload = build_payload(
        live.test(),
        live.adapter().unwrap_or("(unknown)"),
        "gwtrace/v1 (live)",
        None,
        1.0,
        &timeline,
        live.logs(),
    );
    let json = serde_json::to_string(&payload).unwrap_or_else(|_| "{\"ticks\":[]}".into());
    embed_payload(&json)
}

/// Embed the payload JSON into the template — angle brackets are escaped
/// so the script data can never close its own tag.
fn embed_payload(json: &str) -> String {
    let json = json.replace('<', "\\u003c").replace('>', "\\u003e");
    html_template(&json)
}

/// The emitter's single payload builder (§12): archive and live captures
/// differ only in where the header strings and logs come from — the
/// scrubber payload itself is the timeline's, verbatim. `resolution` is
/// the archive's recorded canvas (`None` on live captures, which have no
/// honest meta — the fallback extent rides the overlay rows themselves).
fn build_payload<'a>(
    test: &'a str,
    adapter: &'a str,
    schema: &'a str,
    resolution: Option<(u32, u32)>,
    scale: f64,
    timeline: &'a Timeline,
    logs: &'a [String],
) -> Payload<'a> {
    // The replayable §13 overlay (deep-inspect mode): one plan per
    // snapshot, through the same cost model the live session speaks.
    let overlays: Vec<OverlayRow> = crate::overlay::snapshot_replay_plans(timeline)
        .into_iter()
        .map(|(frame, plan)| OverlayRow {
            frame,
            outline: plan.hover.map(|r| [r.x0, r.y0, r.x1, r.y1]),
            badges: plan
                .badges
                .iter()
                .map(|b| OverlayBadgeRow {
                    text: b.text.clone(),
                    at: [b.at.0, b.at.1],
                })
                .collect(),
        })
        .collect();

    let canvas = resolution.map_or_else(
        || overlay_extent(&overlays),
        |(w, h)| [f64::from(w), f64::from(h)],
    );

    let ticks = timeline
        .ticks
        .iter()
        .map(|tick| TickRow {
            frame: tick.frame_seq,
            hash: tick.hash,
            clock: tick.clock_command.as_deref(),
            has_frame: tick.has_frame,
            events: tick
                .events
                .iter()
                .map(|ev| EventRow {
                    seq: ev.seq,
                    kind: ev.kind.as_str(),
                    detail: &ev.detail,
                })
                .collect(),
        })
        .collect();

    let snapshots = timeline
        .snapshot_payloads()
        .iter()
        .map(|(frame, nodes)| SnapshotRow {
            frame: *frame,
            nodes: nodes
                .iter()
                .map(|n| NodeRow {
                    id: n.id,
                    parent: n.parent,
                    role: n.role.as_str(),
                    label: n.label.as_deref(),
                    value: n.value.as_deref(),
                    bounds: n.bounds,
                })
                .collect(),
        })
        .collect();

    // The §12 ghost replay's data half: the input rows' structured
    // facts, walked off the ticks in seq order.
    let mut pointers = Vec::new();
    let mut keys = Vec::new();
    for tick in &timeline.ticks {
        for ev in &tick.events {
            if let Some(p) = ev.pointer {
                pointers.push(PointerGhostRow {
                    frame: tick.frame_seq,
                    x: p.x,
                    y: p.y,
                    pressed: p.pressed,
                });
            }
            if let Some(k) = &ev.key {
                keys.push(KeyGhostRow {
                    frame: tick.frame_seq,
                    key: k.key.clone(),
                });
            }
        }
    }

    let logs = logs.iter().map(String::as_str).collect();

    Payload {
        test,
        adapter,
        schema,
        canvas,
        scale,
        ticks,
        snapshots,
        overlays,
        pointers,
        keys,
        logs,
    }
}

/// The live capture's fallback canvas: the overlay rows' own extent plus
/// a small margin — computed, never invented (the archive's resolution
/// is the honest source when it exists).
fn overlay_extent(overlays: &[OverlayRow]) -> [f64; 2] {
    const MARGIN: f64 = 24.0;
    let mut max_x = 1.0f64;
    let mut max_y = 1.0f64;
    for row in overlays {
        for badge in &row.badges {
            max_x = max_x.max(badge.at[0]);
            max_y = max_y.max(badge.at[1]);
        }
        if let Some([_, _, x1, y1]) = row.outline {
            max_x = max_x.max(x1);
            max_y = max_y.max(y1);
        }
    }
    [max_x + MARGIN, max_y + MARGIN]
}

const HTML_HEAD: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Guiwright trace viewer</title>
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
  :root { color-scheme: dark; --bg: #14161a; --panel: #1c1f24; --line: #2b3038;
          --fg: #dfe3e8; --dim: #8b939e; --accent: #4f9cf9; --warn: #f9a54f; }
  * { box-sizing: border-box; }
  body { margin: 0; font: 13px/1.45 ui-monospace, "Cascadia Mono", Menlo, monospace;
         background: var(--bg); color: var(--fg); display: flex; flex-direction: column;
         height: 100vh; }
  header { padding: 10px 14px; border-bottom: 1px solid var(--line); display: flex;
           gap: 12px; align-items: baseline; }
  header h1 { font-size: 14px; margin: 0; }
  header .meta { color: var(--dim); }
  #scrubber-wrap { padding: 8px 14px; border-bottom: 1px solid var(--line);
                   background: var(--panel); }
  #scrubber { width: 100%; accent-color: var(--accent); }
  #tick-info { color: var(--dim); margin-top: 4px; min-height: 1.2em; }
  main { flex: 1; display: grid; grid-template-columns: 1.2fr 1fr; min-height: 0; }
  section { border-right: 1px solid var(--line); overflow: auto; padding: 10px 14px; }
  section:last-child { border-right: none; }
  h2 { font-size: 12px; text-transform: uppercase; letter-spacing: .08em;
       color: var(--dim); margin: 0 0 8px; }
  .tree ul { list-style: none; margin: 0; padding-left: 18px; }
  .tree > ul { padding-left: 0; }
  .node { padding: 1px 4px; border-radius: 3px; cursor: pointer; white-space: nowrap; }
  .node:hover { background: #262b33; }
  .node.removed { color: var(--warn); text-decoration: line-through; }
  .node.focused { outline: 1px solid var(--accent); }
  .role { color: var(--accent); }
  .label { color: var(--dim); }
  .pending { color: var(--warn); }
  .ev { padding: 2px 0; border-bottom: 1px dashed var(--line); }
  .ev .kind { color: var(--accent); text-transform: uppercase; font-size: 11px;
              margin-right: 6px; }
  .ev.clock .kind { color: var(--warn); }
  .log { color: var(--dim); white-space: pre-wrap; }
  .framebox { margin-top: 8px; }
  .framebox img { max-width: 100%; border: 1px solid var(--line); }
  .overlay-title { color: var(--dim); margin: 8px 0 4px; }
  .overlay-svg { max-width: 100%; border: 1px solid var(--line);
                 background: #0d0f12; display: block; }
  .overlay-svg rect.outline { fill: none; stroke: var(--accent); stroke-width: 2; }
  .overlay-svg .ghost-trail { fill: none; stroke: var(--warn); stroke-width: 1.5;
                              stroke-dasharray: 2 3; opacity: .8; }
  .overlay-svg .ghost-cursor { fill: none; stroke: var(--warn); stroke-width: 2; }
  .overlay-svg .ghost-pressed { fill: rgba(249,165,79,.35); stroke: none; }
  .overlay-svg .keycap { fill: #22262c; stroke: var(--line); }
  .overlay-svg .keycap-text { fill: var(--fg); font-size: 11px;
                              font-family: inherit; }
  .overlay-svg rect.badge-box { fill: rgba(79,156,249,.08); stroke: #3a4350; }
  .overlay-svg text.badge { fill: var(--fg); font-size: 11px;
                            font-family: ui-monospace, monospace; }
  .overlay-svg .empty { fill: var(--dim); font-size: 12px;
                        font-family: ui-monospace, monospace; }
</style>
</head>
<body>
<header>
  <h1>Guiwright trace</h1>
  <span class="meta" id="meta"></span>
</header>
<div id="scrubber-wrap">
  <input id="scrubber" type="range" min="0" max="0" value="0">
  <div id="tick-info"></div>
</div>
<main>
  <section class="tree"><h2>UI tree</h2><div id="tree"></div>
    <div class="framebox" id="framebox"></div>
  </section>
  <section>
    <h2>Events</h2><div id="events"></div>
    <h2>Logs</h2><div id="logs"></div>
  </section>
</main>
<script>
"#;

const HTML_TAIL: &str = r#"
// The payload assignment is emitted (by `html_template`) before this
// read — the M2-era template read `const PAYLOAD` first and the whole
// page rendered nothing (the guard test pins the order).
const PAYLOAD = window.__GW_TRACE__;
document.getElementById("meta").textContent =
  `${PAYLOAD.test} — adapter ${PAYLOAD.adapter} — ${PAYLOAD.schema}`;

const ticks = PAYLOAD.ticks;
const scrubber = document.getElementById("scrubber");
scrubber.max = Math.max(ticks.length - 1, 0);

function snapshotAt(frame) {
  let best = null;
  for (const snap of PAYLOAD.snapshots) {
    if (snap.frame <= frame) best = snap;
    else break;
  }
  return best;
}

function renderTree(frame) {
  const snap = snapshotAt(frame);
  const el = document.getElementById("tree");
  if (!snap) { el.textContent = "(no snapshot yet)"; return; }
  const byParent = new Map();
  for (const n of snap.nodes) {
    const key = n.parent === null ? 0 : n.parent;
    (byParent.get(key) || byParent.set(key, []).get(key)).push(n);
  }
  // The tree view shows the snapshot payload verbatim; diffs ride the
  // pending-change flags the timeline resolves, not a JS-side re-walk.
  let html = "<ul>";
  const walk = (parent) => {
    const kids = byParent.get(parent) || [];
    for (const n of kids) {
      html += `<li><div class="node" data-id="${n.id}">` +
        `<span class="role">${n.role}</span>` +
        (n.label ? ` <span class="label">“${n.label}”</span>` : "") +
        (n.value ? ` <span class="label">= ${n.value}</span>` : "") +
        `</div>`;
      const grandkids = byParent.get(n.id);
      if (grandkids) { html += "<ul>"; walk(n.id); html += "</ul>"; }
      html += "</li>";
    }
  };
  walk(0);
  html += "</ul>";
  el.innerHTML = html;
}

function renderEvents(frame) {
  const ev = document.getElementById("events");
  const upto = ticks.filter(t => t.frame <= frame);
  const recent = upto.slice(-30).reverse();
  ev.innerHTML = recent.map(t =>
    t.events.map(e =>
      `<div class="ev ${e.kind === "clock" ? "clock" : ""}">` +
      `<span class="kind">${e.kind}</span>@f${t.frame} ${escapeHtml(e.detail)}</div>`
    ).join("") || `<div class="ev"><span class="kind">frame</span>@f${t.frame}</div>`
  ).join("");
}

function renderLogs() {
  document.getElementById("logs").innerHTML =
    PAYLOAD.logs.map(l => `<div class="log">${escapeHtml(l)}</div>`).join("")
    || "<div class='log'>(no log lines)</div>";
}

function escapeHtml(s) {
  return s.replace(/[&<>"']/g, c =>
    ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
}

// The replayable §13 overlay (deep-inspect mode): the nearest snapshot's
// replayed plan — full-tree badges + the recorded focus outline — drawn
// as an SVG layer against the payload canvas.
function overlayAt(frame) {
  let best = null;
  for (const row of PAYLOAD.overlays || []) {
    if (row.frame <= frame) best = row;
    else break;
  }
  return best;
}

// The §12 ghost replay (the "input replay overlay" half): the recorded
// pointer path drawn over the canvas — the last position ≤ the tick is
// the cursor, the recent positions the dashed trail, the pressed flag the
// filled ring, the last key a keycap beside it. Coordinates are logical
// px (§9); they scale into the canvas' physical space.
function ghostAt(frame) {
  const ps = (PAYLOAD.pointers || []).filter(p => p.frame <= frame);
  const ks = (PAYLOAD.keys || []).filter(k => k.frame <= frame);
  return { trail: ps.slice(-14), cursor: ps[ps.length - 1] || null,
           key: ks[ks.length - 1] || null };
}

function renderOverlay(frame) {
  const box = document.getElementById("framebox");
  const [w, h] = PAYLOAD.canvas || [100, 100];
  const row = overlayAt(frame);
  let svg = `<h2 class="overlay-title">Overlay — deep inspect (§13)</h2>` +
    `<svg class="overlay-svg" viewBox="0 0 ${w} ${h}" role="img">`;
  if (!row || (row.badges.length === 0 && !row.outline)) {
    svg += `<text class="empty" x="12" y="24">(no overlay facts at this frame)</text>`;
  } else {
    if (row.outline) {
      const [x0, y0, x1, y1] = row.outline;
      svg += `<rect class="outline" x="${x0}" y="${y0}" width="${x1 - x0}" height="${y1 - y0}"/>`;
    }
    const ghost = ghostAt(frame);
    if (ghost.cursor) {
      const s = PAYLOAD.scale || 1;
      const pts = ghost.trail.map(p => `${p.x * s},${p.y * s}`).join(" ");
      if (ghost.trail.length > 1) {
        svg += `<polyline class="ghost-trail" points="${pts}"/>`;
      }
      const cx = ghost.cursor.x * s;
      const cy = ghost.cursor.y * s;
      svg += `<circle class="ghost-cursor" data-id="ghost" cx="${cx}" cy="${cy}" r="7"/>`;
      if (ghost.cursor.pressed) {
        svg += `<circle class="ghost-pressed" cx="${cx}" cy="${cy}" r="4"/>`;
      }
      if (ghost.key) {
        const kw = 12 + ghost.key.key.length * 7;
        const kx = Math.min(cx + 10, w - kw - 4);
        const ky = Math.max(4, cy - 26);
        svg += `<rect class="keycap" x="${kx}" y="${ky}" width="${kw}" height="18" rx="3"/>` +
          `<text class="keycap-text" x="${kx + kw / 2}" y="${ky + 13}" text-anchor="middle">${escapeHtml(ghost.key.key)}</text>`;
      }
    } else if (!row) {
      svg += `<text class="empty" x="12" y="40">(no input replay facts)</text>`;
    }
    for (const b of row.badges) {
      const bw = Math.min(w - 4, 8 + b.text.length * 6.6);
      const bh = 16;
      const bx = Math.max(2, Math.min(b.at[0] - bw / 2, w - bw - 2));
      const by = Math.max(2, Math.min(b.at[1] - bh / 2, h - bh - 2));
      svg += `<g><rect class="badge-box" x="${bx}" y="${by}" width="${bw}" height="${bh}" rx="3"/>` +
        `<text class="badge" x="${bx + 4}" y="${by + 12}">${escapeHtml(b.text)}</text></g>`;
    }
  }
  svg += `</svg>`;
  box.innerHTML = svg;
}

function show(index) {
  const tick = ticks[index];
  if (!tick) return;
  scrubber.value = index;
  const parts = [`frame ${tick.frame}`];
  // JSON null (serde None) is not `undefined` — the loose check covers
  // both, the strict one threw on any hash-less tick.
  if (tick.hash != null) parts.push(`hash ${tick.hash.toString(16)}`);
  if (tick.clock) parts.push(`clock ${tick.clock}`);
  if (tick.has_frame) parts.push("frame stored");
  document.getElementById("tick-info").textContent = parts.join(" · ");
  renderTree(tick.frame);
  renderEvents(tick.frame);
  renderOverlay(tick.frame);
}

scrubber.addEventListener("input", () => show(Number(scrubber.value)));
renderLogs();
show(ticks.length > 0 ? ticks.length - 1 : 0);
</script>
</body>
</html>
"#;

fn html_template(payload_json: &str) -> String {
    format!("{HTML_HEAD}\nwindow.__GW_TRACE__ = {payload_json};\n{HTML_TAIL}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_payload_is_assigned_before_the_scrubber_reads_it() {
        // The M2-era template read `const PAYLOAD = window.__GW_TRACE__`
        // BEFORE the emitter assigned it — `PAYLOAD` answered `undefined`
        // and the whole scrubber page rendered nothing (the payload rode
        // the file, never the runtime). The assignment is emitted between
        // the two halves of the template; this guard pins the order the
        // runtime needs.
        let html = html_template(r#"{"ticks":[]}"#);
        let assign = html.find("window.__GW_TRACE__ = ").expect("assignment");
        let read = html
            .find("const PAYLOAD = window.__GW_TRACE__")
            .expect("read");
        assert!(assign < read, "assign before read");
    }

    #[test]
    fn the_scrubber_reads_json_nulls_loosely() {
        // serde `None` serializes as JSON `null` — the M2-era strict
        // `!== undefined` check answered true on a hash-less tick and the
        // page threw on `null.toString(16)` before rendering anything.
        assert!(HTML_TAIL.contains("tick.hash != null"), "loose null check");
        assert!(
            !HTML_TAIL.contains("tick.hash !== undefined"),
            "the strict check is gone"
        );
    }

    #[test]
    fn template_embeds_payload_and_is_self_contained() {
        let html = html_template(r#"{"ticks":[{"frame":1}]}"#);
        assert!(html.starts_with("<!doctype html>"));
        assert!(html.contains("window.__GW_TRACE__ = {\"ticks\":[{\"frame\":1}]};"));
        assert!(html.contains("<script>"));
        assert!(html.contains("</html>"));
        // Self-contained: no external asset references.
        assert!(!html.contains("src=\"http"));
        assert!(!html.contains("href=\"http"));
        assert!(!html.contains("import "));
    }

    #[test]
    fn angle_brackets_are_escaped_in_payload() {
        let html = embed_payload(r#"{"logs":["a<b>c"]}"#);
        assert!(
            html.contains("\\u003cb\\u003e"),
            "no raw < inside script data"
        );
        assert!(!html.contains("<b>"), "{html}");
    }

    // --- The live-capture emitter (§12 follow-on, M23) --------------------

    #[test]
    fn a_live_capture_renders_the_same_scrubber() {
        use guiwright_proto::schema::NodeKeyV1;
        use guiwright_proto::schema::SnapshotNodeV1;

        let row = |id: u64, role: &str, name: &str, children: u32| SnapshotNodeV1 {
            key: NodeKeyV1::AccessKit {
                tree: [0u8; 16],
                node: id,
            },
            role: role.into(),
            name: Some(name.into()),
            value: None,
            bounds: Some([0.0, 0.0, 10.0, 10.0]),
            children,
        };

        let mut live = crate::live::LiveTimeline::new("gwviewer-live/0.1");
        live.set_adapter("mock");
        live.record_frame(2, 0x2);
        live.record_event("click", "at (1,1)");
        live.record_log("{\"message\":\"a<b>\"}");
        live.record_snapshot(
            &[row(1, "Window", "W", 1), row(2, "Button", "Save", 0)],
            None,
        );

        let html = render_live_html(&live);
        assert!(html.starts_with("<!doctype html>"), "the same template");
        // The header strings ride the payload JSON; the browser composes
        // the header line (`${PAYLOAD.test} — adapter ${PAYLOAD.adapter}`).
        assert!(
            html.contains(r#""test":"gwviewer-live/0.1""#),
            "the test label"
        );
        assert!(html.contains(r#""adapter":"mock""#), "the adapter name");
        assert!(html.contains("(live)"), "the live schema stamp");
        assert!(html.contains("Save"), "the dump rides the payload");
        assert!(
            html.contains("a\\u003cb\\u003e"),
            "log lines are angle-escaped like the archive path"
        );
        assert!(!html.contains("src=\"http"), "still self-contained");
    }

    #[test]
    fn a_capture_without_an_adapter_names_it_honestly() {
        let live = crate::live::LiveTimeline::new("bare/0.1");
        let html = render_live_html(&live);
        assert!(
            html.contains(r#""adapter":"(unknown)""#),
            "the honest unknown: {html:.200}"
        );
    }
}
