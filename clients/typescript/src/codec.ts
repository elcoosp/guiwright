/**
 * GWP codec: `GwpRequest`/`GwpResponse` ⇄ postcard bytes, exactly the
 * envelope the Rust `guiwright-proto` produces (golden-pinned by
 * `test/codec.test.ts` against vectors captured from Rust).
 */

import {
  type CapsV1,
  ClockV1,
  type DescribedNode,
  type DescribedIdentityNode,
  type DescribedEditableNode,
  type DescribedIdentityStateNode,
  type CheckedState,
  type ClockCmd,
  ErrorCode,
  GwpRequest,
  GwpResponse,
  type GwpResponse as GwpResponseT,
  type InputEvent,
  InputEventV1,
  InspectV1,
  MockV1,
  type MockCmd,
  type NodeKey,
  NodeKeyV1,
  type Nth,
  NthV1,
  RequestV1,
  type ResolvedMatch,
  type Selector,
  SelectorV1,
  SemActionV1,
  type SemAction,
  type TextMatchV1,
  type TraceCmd,
  TraceV1,
  type VideoCmd,
  VideoV1,
  type WindowCmd,
  type WindowInfoV1,
  WindowV1,
  type GestureCmd,
  GestureV1,
  type ScreenshotCmd,
  ScreenshotV1,
  type SnapshotCmd,
  SnapshotV1,
  type SnapshotNodeV1,
  SubscribeV1,
  type SubscribeCmd,
  EventKindV1,
  type EventKind,
  type EventV1,
} from "./schema.ts";
import { Decoder, Encoder } from "./postcard.ts";

// --- Encoding ----------------------------------------------------------------

/** Bytes ⇄ hex (the JSON form of the `[u8; 16]` AccessKit TreeId). */
export function toHex(bytes: Uint8Array): string {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

function hexToBytes(hex: string): Uint8Array {
  const clean = hex.length % 2 === 0 ? hex : `0${hex}`;
  const out = new Uint8Array(clean.length / 2);
  for (let i = 0; i < out.length; i += 1) {
    out[i] = parseInt(clean.slice(i * 2, i * 2 + 2), 16);
  }
  return out;
}

export function encodeRequest(req: GwpRequest): Uint8Array {
  const enc = new Encoder();
  enc.u32(GwpRequest.V1); // envelope
  switch (req.kind) {
    case "hello":
      enc.u32(RequestV1.Hello).u32(req.proto_version).str(req.agent);
      break;
    case "ping":
      enc.u32(RequestV1.Ping);
      break;
    case "tree_snapshot":
      enc.u32(RequestV1.TreeSnapshot);
      break;
    case "resolve":
      enc.u32(RequestV1.Resolve);
      encodeSelector(enc, req.selector);
      enc.u64(req.timeout_ms);
      break;
    case "resolve_all":
      // §8.2 set read (M30): the enumeration never waits — selector only.
      enc.u32(RequestV1.ResolveAll);
      encodeSelector(enc, req.selector);
      break;
    case "hit_test":
      // §8.3 hit-test read (M32): the point only — the read never waits.
      enc.u32(RequestV1.HitTest).f64(req.x).f64(req.y);
      break;
    case "describe":
      // §8.1 node-describe read (M36): the dump-row handle plus the
      // generation it was minted at (the Action boundary's guard).
      enc.u32(RequestV1.Describe);
      encodeNodeKey(enc, req.node);
      enc.u32(req.generation);
      break;
    case "describe_all":
      // §8.2 set read carrying facts (M39): the ResolveAll payload's
      // exact shape — the walk enumerates, the rows carry the facts.
      enc.u32(RequestV1.DescribeAll);
      encodeSelector(enc, req.selector);
      break;
    case "describe_all_identity":
      // §8.2 set read carrying the description fact (M64): the same
      // payload — the walk enumerates, the rows carry the identity four
      // plus the description (the M39 encodings stay byte-pinned).
      enc.u32(RequestV1.DescribeAllIdentity);
      encodeSelector(enc, req.selector);
      break;
    case "describe_identity":
      // §8.1 identity fact set at handle width (M66): the M36 Describe
      // payload's exact shape — the dump-row handle plus the generation
      // it was minted at (the Action boundary's guard).
      enc.u32(RequestV1.DescribeIdentity);
      encodeNodeKey(enc, req.node);
      enc.u32(req.generation);
      break;
    case "describe_identity_state":
      // §8.1 identity row's state facts at handle width (M68): the M36
      // Describe payload's exact shape — the m66 payload-reuse rule, one
      // more domain (the frame differs from describe_identity only in
      // the variant byte).
      enc.u32(RequestV1.DescribeIdentityState);
      encodeNodeKey(enc, req.node);
      enc.u32(req.generation);
      break;
    case "describe_all_identity_state":
      // §8.1 state facts at set width (M70): the M64 walk payload's
      // exact shape — the m64 payload-reuse rule at set width (the frame
      // differs from describe_all_identity only in the variant byte).
      enc.u32(RequestV1.DescribeAllIdentityState);
      encodeSelector(enc, req.selector);
      break;
    case "describe_all_editable":
      // §8.1 effective read-only fact at set width (m28's deferred half):
      // the M64 walk payload's exact shape — the m64 payload-reuse rule
      // (the frame differs from describe_all_identity_state only in the
      // variant byte).
      enc.u32(RequestV1.DescribeAllEditable);
      encodeSelector(enc, req.selector);
      break;
    case "action":
      enc.u32(RequestV1.Action);
      encodeNodeKey(enc, req.node);
      enc.u32(req.generation);
      encodeSemAction(enc, req.action);
      enc.bool(req.force);
      enc.u64(req.timeout_ms);
      break;
    case "input":
      enc.u32(RequestV1.Input).seqLen(req.events.length);
      for (const ev of req.events) encodeInputEvent(enc, ev);
      break;
    case "clock":
      enc.u32(RequestV1.Clock);
      encodeClockCmd(enc, req.cmd);
      break;
    case "mock":
      enc.u32(RequestV1.Mock);
      encodeMockCmd(enc, req.cmd);
      break;
    case "inspect":
      enc.u32(RequestV1.Inspect);
      switch (req.cmd.kind) {
        case "start_recording":
          enc.u32(InspectV1.StartRecording);
          break;
        case "stop_recording":
          enc.u32(InspectV1.StopRecording);
          break;
        case "enable_overlay":
          enc.u32(InspectV1.EnableOverlay);
          break;
        case "disable_overlay":
          enc.u32(InspectV1.DisableOverlay);
          break;
        case "highlight":
          enc.u32(InspectV1.Highlight);
          enc.optionTag(req.cmd.node !== null);
          if (req.cmd.node !== null) encodeNodeKey(enc, req.cmd.node);
          break;
      }
      break;
    case "video":
      enc.u32(RequestV1.Video);
      encodeVideoCmd(enc, req.cmd);
      break;
    case "trace":
      enc.u32(RequestV1.Trace);
      encodeTraceCmd(enc, req.cmd);
      break;
    case "window":
      enc.u32(RequestV1.Window);
      encodeWindowCmd(enc, req.cmd);
      break;
    case "gesture":
      enc.u32(RequestV1.Gesture);
      encodeGestureCmd(enc, req.cmd);
      break;
    case "screenshot":
      enc.u32(RequestV1.Screenshot);
      encodeScreenshotCmd(enc, req.cmd);
      break;
    case "snapshot":
      enc.u32(RequestV1.Snapshot);
      encodeSnapshotCmd(enc, req.cmd);
      break;
    case "subscribe":
      enc.u32(RequestV1.Subscribe);
      encodeSubscribeCmd(enc, req.cmd);
      break;
    case "bye":
      enc.u32(RequestV1.Bye);
      break;
  }
  return enc.finish();
}

function encodeSubscribeCmd(enc: Encoder, cmd: SubscribeCmd): void {
  switch (cmd.kind) {
    case "on": {
      enc.u32(SubscribeV1.On);
      enc.u32(cmd.kinds.length);
      for (const kind of cmd.kinds) {
        switch (kind) {
          case "tree_changed":
            enc.u32(EventKindV1.TreeChanged);
            break;
          case "frame_presented":
            enc.u32(EventKindV1.FramePresented);
            break;
          case "log":
            enc.u32(EventKindV1.Log);
            break;
        }
      }
      break;
    }
    case "off":
      enc.u32(SubscribeV1.Off);
      break;
    case "resume": {
      // The re-attach cursor (the m18 record's named §7 follow-on):
      // the `On` shape's kinds, then the two u64 varint seqs.
      enc.u32(SubscribeV1.Resume);
      enc.u32(cmd.kinds.length);
      for (const kind of cmd.kinds) {
        switch (kind) {
          case "tree_changed":
            enc.u32(EventKindV1.TreeChanged);
            break;
          case "frame_presented":
            enc.u32(EventKindV1.FramePresented);
            break;
          case "log":
            enc.u32(EventKindV1.Log);
            break;
        }
      }
      enc.u64(cmd.cursor.tree_seq);
      enc.u64(cmd.cursor.frame_seq);
      break;
    }
  }
}

function encodeSelector(enc: Encoder, sel: Selector): void {
  switch (sel.kind) {
    case "role":
      enc.u32(SelectorV1.Role).str(sel.role);
      encodeTextMatchOption(enc, sel.name);
      break;
    case "label":
      enc.u32(SelectorV1.Label);
      encodeTextMatch(enc, sel.match);
      break;
    case "text":
      enc.u32(SelectorV1.Text);
      encodeTextMatch(enc, sel.match);
      break;
    case "test_id":
      enc.u32(SelectorV1.TestId).str(sel.id);
      break;
    case "value":
      enc.u32(SelectorV1.Value);
      encodeTextMatch(enc, sel.match);
      break;
    case "all":
      enc.u32(SelectorV1.All).seqLen(sel.selectors.length);
      for (const s of sel.selectors) encodeSelector(enc, s);
      break;
    case "filter":
      // The m34 filter row (index 6): source, has_text, has_not, nth —
      // the field order the Rust enum serializes, Options as tags.
      enc.u32(SelectorV1.Filter);
      encodeSelector(enc, sel.source);
      encodeTextMatchOption(enc, sel.has_text);
      enc.optionTag(sel.has_not !== null);
      if (sel.has_not !== null) encodeSelector(enc, sel.has_not);
      enc.optionTag(sel.nth !== null);
      if (sel.nth !== null) encodeNth(enc, sel.nth);
      break;
    case "has":
      // The appended positive-filter variant (index 7): source, then the
      // inner selector — the same order the Rust enum fields serialize.
      enc.u32(SelectorV1.Has);
      encodeSelector(enc, sel.source);
      encodeSelector(enc, sel.has);
      break;
    case "text_regex":
      // The regex text probes (the m34 standing note cashed): the
      // appended rows, indices 8–12 — the pattern source as the string
      // payload, the case rule riding the pattern's inline flags.
      enc.u32(SelectorV1.TextRegex).str(sel.pattern);
      break;
    case "label_regex":
      enc.u32(SelectorV1.LabelRegex).str(sel.pattern);
      break;
    case "value_regex":
      enc.u32(SelectorV1.ValueRegex).str(sel.pattern);
      break;
    case "role_name_regex":
      enc.u32(SelectorV1.RoleNameRegex).str(sel.role).str(sel.pattern);
      break;
    case "has_text_regex":
      enc.u32(SelectorV1.HasTextRegex);
      encodeSelector(enc, sel.source);
      enc.str(sel.pattern);
      break;
  }
}

function encodeNth(enc: Encoder, nth: Nth): void {
  switch (nth.kind) {
    case "first":
      enc.u32(NthV1.First);
      break;
    case "last":
      enc.u32(NthV1.Last);
      break;
    case "index":
      enc.u32(NthV1.Index).u32(nth.index);
      break;
  }
}

function encodeTextMatch(enc: Encoder, m: TextMatchV1): void {
  enc.str(m.text).bool(m.exact).bool(m.ignore_case);
}

function encodeTextMatchOption(enc: Encoder, m: TextMatchV1 | null): void {
  enc.optionTag(m !== null);
  if (m !== null) encodeTextMatch(enc, m);
}

function encodeNodeKey(enc: Encoder, key: NodeKey): void {
  switch (key.kind) {
    case "accesskit":
      enc
        .u32(NodeKeyV1.AccessKit)
        .raw(hexToBytes(key.tree))
        .u64(key.node);
      break;
    case "logical":
      enc.u32(NodeKeyV1.Logical).str(key.adapter).u64(key.id);
      break;
  }
}

function encodeSemAction(enc: Encoder, action: SemAction): void {
  switch (action.kind) {
    case "click":
      enc.u32(SemActionV1.Click);
      break;
    case "double_click":
      enc.u32(SemActionV1.DoubleClick);
      break;
    case "set_value":
      enc.u32(SemActionV1.SetValue).str(action.text);
      break;
    case "focus":
      enc.u32(SemActionV1.Focus);
      break;
    case "blur":
      enc.u32(SemActionV1.Blur);
      break;
    case "hover":
      enc.u32(SemActionV1.Hover);
      break;
    case "press":
      enc.u32(SemActionV1.Press).str(action.key).seqLen(action.modifiers.length);
      for (const m of action.modifiers) enc.str(m);
      break;
    case "scroll":
      enc.u32(SemActionV1.Scroll).f64(action.dx).f64(action.dy);
      break;
    case "check":
      enc.u32(SemActionV1.Check);
      break;
    case "uncheck":
      enc.u32(SemActionV1.Uncheck);
      break;
    case "select_option":
      enc.u32(SemActionV1.SelectOption).str(action.option);
      break;
    case "scroll_into_view_if_needed":
      enc.u32(SemActionV1.ScrollIntoView);
      break;
  }
}

function encodeInputEvent(enc: Encoder, ev: InputEvent): void {
  switch (ev.kind) {
    case "pointer_down":
      enc.u32(InputEventV1.PointerDown).f64(ev.x).f64(ev.y).u32(ev.button);
      break;
    case "pointer_up":
      enc.u32(InputEventV1.PointerUp).f64(ev.x).f64(ev.y).u32(ev.button);
      break;
    case "pointer_move":
      enc.u32(InputEventV1.PointerMove).f64(ev.x).f64(ev.y);
      break;
    case "wheel":
      enc.u32(InputEventV1.Wheel).f64(ev.dx).f64(ev.dy);
      break;
    case "key_down":
      enc.u32(InputEventV1.KeyDown).str(ev.key).seqLen(ev.modifiers.length);
      for (const m of ev.modifiers) enc.str(m);
      break;
    case "key_up":
      enc.u32(InputEventV1.KeyUp).str(ev.key).seqLen(ev.modifiers.length);
      for (const m of ev.modifiers) enc.str(m);
      break;
    case "text_input":
      enc.u32(InputEventV1.TextInput).str(ev.text);
      break;
  }
}

function encodeClockCmd(enc: Encoder, cmd: ClockCmd): void {
  switch (cmd.kind) {
    case "install_virtual":
      enc.u32(ClockV1.InstallVirtual);
      break;
    case "fast_forward":
      enc.u32(ClockV1.FastForward).u64(cmd.ms);
      break;
    case "run_for":
      enc.u32(ClockV1.RunFor).u64(cmd.ms);
      break;
    case "pause":
      enc.u32(ClockV1.Pause);
      break;
    case "resume":
      enc.u32(ClockV1.Resume);
      break;
    case "set_time":
      enc.u32(ClockV1.SetTime).u64(cmd.ms);
      break;
    case "state":
      enc.u32(ClockV1.State);
      break;
  }
}

function encodeMockCmd(enc: Encoder, cmd: MockCmd): void {
  switch (cmd.kind) {
    case "install_seam":
      enc.u32(MockV1.InstallSeam).str(cmd.id);
      enc.optionTag(cmd.response !== null);
      if (cmd.response !== null) enc.str(cmd.response);
      break;
    case "clear":
      enc.u32(MockV1.Clear).str(cmd.id);
      break;
    case "reset_state":
      enc.u32(MockV1.ResetState).str(cmd.scope);
      break;
    case "call":
      enc.u32(MockV1.Call).str(cmd.id).str(cmd.scope);
      break;
  }
}

function encodeVideoCmd(enc: Encoder, cmd: VideoCmd): void {
  switch (cmd.kind) {
    case "start":
      enc.u32(VideoV1.Start).u32(cmd.opts.fps);
      enc.optionTag(cmd.opts.dir !== null);
      if (cmd.opts.dir !== null) enc.str(cmd.opts.dir);
      break;
    case "stop":
      enc.u32(VideoV1.Stop);
      break;
  }
}

function encodeTraceCmd(enc: Encoder, cmd: TraceCmd): void {
  switch (cmd.kind) {
    case "start":
      enc.u32(TraceV1.Start).str(cmd.opts.test);
      enc.optionTag(cmd.opts.dir !== null);
      if (cmd.opts.dir !== null) enc.str(cmd.opts.dir);
      break;
    case "stop":
      enc.u32(TraceV1.Stop);
      break;
  }
}

function encodeWindowCmd(enc: Encoder, cmd: WindowCmd): void {
  switch (cmd.kind) {
    case "list":
      enc.u32(WindowV1.List);
      break;
    case "use":
      enc.u32(WindowV1.Use).str(cmd.handle);
      break;
  }
}

function encodeGestureCmd(enc: Encoder, cmd: GestureCmd): void {
  switch (cmd.kind) {
    case "click":
      enc.u32(GestureV1.Click).f64(cmd.x).f64(cmd.y).u32(cmd.button).u32(cmd.count);
      break;
    case "drag":
      enc
        .u32(GestureV1.Drag)
        .f64(cmd.from_x)
        .f64(cmd.from_y)
        .f64(cmd.to_x)
        .f64(cmd.to_y)
        .u32(cmd.button);
      break;
    case "wheel":
      enc.u32(GestureV1.Wheel).f64(cmd.dx).f64(cmd.dy);
      break;
    case "key":
      enc.u32(GestureV1.Key).str(cmd.key).seqLen(cmd.modifiers.length);
      for (const m of cmd.modifiers) enc.str(m);
      break;
    case "type":
      enc.u32(GestureV1.Type).str(cmd.text);
      break;
  }
}

function encodeScreenshotCmd(enc: Encoder, cmd: ScreenshotCmd): void {
  switch (cmd.kind) {
    case "window":
      enc.u32(ScreenshotV1.Window);
      break;
    case "element":
      enc.u32(ScreenshotV1.Element);
      encodeSelector(enc, cmd.selector);
      enc.u64(cmd.timeout_ms);
      break;
  }
}

function encodeSnapshotCmd(enc: Encoder, cmd: SnapshotCmd): void {
  switch (cmd.kind) {
    case "full":
      enc.u32(SnapshotV1.Full);
      break;
    case "filtered":
      enc.u32(SnapshotV1.Filtered);
      encodeSelector(enc, cmd.selector);
      enc.u64(cmd.timeout_ms);
      break;
  }
}

// --- Decoding ----------------------------------------------------------------

export function decodeResponse(bytes: Uint8Array): GwpResponseT {
  const dec = new Decoder(bytes);
  const envelope = dec.u32();
  if (envelope !== GwpResponse.V1) {
    throw new Error(`unknown response envelope ${envelope}`);
  }
  const variant = dec.u32();
  return decodeResponseInner(variant, dec);
}

function decodeResponseInner(variant: number, dec: Decoder): GwpResponseT {
  switch (variant) {
    case 0: {
      const proto_version = dec.u32();
      const session_id = dec.str();
      const tree_seq = dec.u64n();
      const frame_seq = dec.u64n();
      const adapter = decodeAdapterInfo(dec);
      return { kind: "welcome", proto_version, session_id, tree_seq, frame_seq, adapter };
    }
    case 1:
      return { kind: "pong" };
    case 2: {
      const tree_seq = dec.u64n();
      const node_count = dec.u64n();
      return { kind: "tree_snapshot", tree_seq, node_count };
    }
    case 3: {
      const node = decodeNodeKey(dec);
      const generation = dec.u32();
      const rect = dec.optionTag()
        ? ([dec.f64(), dec.f64(), dec.f64(), dec.f64()] as [number, number, number, number])
        : null;
      return { kind: "resolved", node, generation, rect };
    }
    case 4: {
      const frame_seq = dec.u64n();
      const detail = dec.str();
      return { kind: "action_done", frame_seq, detail };
    }
    case 5: {
      const frame_seq = dec.u64n();
      return { kind: "input_queued", frame_seq };
    }
    case 6: {
      const virtual_time_ms = dec.optionTag() ? dec.u64n() : null;
      const paused = dec.bool();
      const steps = dec.u64n();
      return { kind: "clock_state", virtual_time_ms, paused, steps };
    }
    case 7: {
      const id = dec.str();
      const detail = dec.str();
      return { kind: "mock_done", id, detail };
    }
    case 8: {
      const code = dec.str();
      const warnings: string[] = [];
      const n = dec.varint();
      for (let i = 0; i < n; i += 1) warnings.push(dec.str());
      return { kind: "codegen", code, warnings };
    }
    case 9: {
      const code = dec.u32();
      const message = dec.str();
      return { kind: "error", code, message };
    }
    case 10:
      return { kind: "bye" };
    case 11: {
      const path = dec.str();
      const frames = dec.u64n();
      const dropped = dec.u64n();
      const duration_ms = dec.u64n();
      return { kind: "video_file", path, frames, dropped, duration_ms };
    }
    case 12: {
      const n = dec.varint();
      const windows: WindowInfoV1[] = [];
      for (let i = 0; i < n; i += 1) {
        windows.push({ handle: dec.str(), title: dec.str(), focused: dec.bool() });
      }
      return { kind: "windows", windows };
    }
    case 13: {
      const handle = dec.str();
      return { kind: "window_used", handle };
    }
    case 14: {
      const frame_seq = dec.u64n();
      const detail = dec.str();
      return { kind: "gesture_done", frame_seq, detail };
    }
    case 15: {
      const frame_seq = dec.u64n();
      const width = dec.u32();
      const height = dec.u32();
      const png = dec.raw(dec.varint());
      return { kind: "shot", frame_seq, width, height, png };
    }
    case 16: {
      const tree_seq = dec.u64n();
      const node_count = dec.u64n();
      const focus = dec.optionTag() ? decodeNodeKey(dec) : null;
      const nodes: SnapshotNodeV1[] = [];
      const n = dec.varint();
      for (let i = 0; i < n; i += 1) nodes.push(decodeSnapshotNode(dec));
      return { kind: "tree_dump", tree_seq, node_count, focus, nodes };
    }
    case 17: {
      const event = decodeEventV1(dec);
      return { kind: "event", event };
    }
    case 18: {
      const n = dec.varint();
      const kinds: EventKind[] = [];
      for (let i = 0; i < n; i += 1) kinds.push(decodeEventKind(dec));
      return { kind: "subscribed", kinds };
    }
    case 19: {
      // §8.2 set read reply (M30): one ResolvedMatch row per match,
      // document order.
      const n = dec.varint();
      const matches: ResolvedMatch[] = [];
      for (let i = 0; i < n; i += 1) matches.push(decodeResolvedMatch(dec));
      return { kind: "resolved_all", matches };
    }
    case 20: {
      // §8.3 hit-test reply (M32): the node under the point as one
      // ResolvedMatch row, null on a miss (the read is total).
      const hit = dec.optionTag() ? decodeResolvedMatch(dec) : null;
      return { kind: "hit_test", hit };
    }
    case 21: {
      // §8.1 node-describe reply (M36): the handle's identity facts —
      // the dump row's facts, one node instead of a walk.
      const node = decodeNodeKey(dec);
      const generation = dec.u32();
      const role = dec.str();
      const name = dec.optionTag() ? dec.str() : null;
      const value = dec.optionTag() ? dec.str() : null;
      const bounds = dec.optionTag()
        ? ([dec.f64(), dec.f64(), dec.f64(), dec.f64()] as [number, number, number, number])
        : null;
      return { kind: "described", node, generation, role, name, value, bounds };
    }
    case 22: {
      // §8.2 set read reply carrying facts (M39): one DescribedNode row
      // per match, document order (the m37 record's standing gap).
      const n = dec.varint();
      const rows: DescribedNode[] = [];
      for (let i = 0; i < n; i += 1) rows.push(decodeDescribedNode(dec));
      return { kind: "described_all", rows };
    }
    case 23: {
      // §8.2 set read reply carrying the description fact (M64): one
      // DescribedIdentityNode row per match, document order (the m62/m63
      // records' reserved wire change).
      const n = dec.varint();
      const rows: DescribedIdentityNode[] = [];
      for (let i = 0; i < n; i += 1) rows.push(decodeDescribedIdentityNode(dec));
      return { kind: "described_all_identity", rows };
    }
    case 24: {
      // §8.1 identity fact set at handle width (M66): the M64 row for
      // the request's handle, echoed (the dump-row rule) — the identity
      // four plus the description fact.
      return { kind: "described_identity", ...decodeDescribedIdentityNode(dec) };
    }
    case 25: {
      // §8.1 identity row's state facts at handle width (M68): the M68
      // row for the request's handle, echoed (the dump-row rule) — the
      // M64 row's fields plus the state three.
      return { kind: "described_identity_state", ...decodeDescribedIdentityStateNode(dec) };
    }
    case 26: {
      // §8.1 identity row's state facts at set width (M70): the M68 row
      // per match, document order (the m68/m69 records' named standing
      // gap — the m64 row-widening rule's fourth link).
      const n = dec.varint();
      const rows: DescribedIdentityStateNode[] = [];
      for (let i = 0; i < n; i += 1) rows.push(decodeDescribedIdentityStateNode(dec));
      return { kind: "described_all_identity_state", rows };
    }
    case 27: {
      // §7 trace domain reply (M97): the finalized gwtrace/v1 archive —
      // the path plus the §12 recorder stats.
      const path = dec.str();
      const events = dec.u64n();
      const frames = dec.u64n();
      const records_dropped = dec.u64n();
      const archive_bytes = dec.u64n();
      return { kind: "trace_file", path, events, frames, records_dropped, archive_bytes };
    }
    case 28: {
      // §8.1 effective read-only fact at set width (m28's deferred half):
      // the M68 row per match with the effective editable fact beside it
      // — the m64 row-widening rule's next link.
      const n = dec.varint();
      const rows: DescribedEditableNode[] = [];
      for (let i = 0; i < n; i += 1) rows.push(decodeDescribedEditableNode(dec));
      return { kind: "described_all_editable", rows };
    }
    default:
      throw new Error(`unknown response variant ${variant}`);
  }
}

function decodeDescribedIdentityNode(dec: Decoder): DescribedIdentityNode {
  const node = decodeNodeKey(dec);
  const generation = dec.u32();
  const role = dec.str();
  const name = dec.optionTag() ? dec.str() : null;
  const value = dec.optionTag() ? dec.str() : null;
  const bounds = dec.optionTag()
    ? ([dec.f64(), dec.f64(), dec.f64(), dec.f64()] as [number, number, number, number])
    : null;
  const description = dec.optionTag() ? dec.str() : null;
  return { node, generation, role, name, value, bounds, description };
}

function decodeDescribedIdentityStateNode(dec: Decoder): DescribedIdentityStateNode {
  const identity = decodeDescribedIdentityNode(dec);
  const focused = dec.bool();
  const enabled = dec.bool();
  const checked = decodeCheckedState(dec);
  return { ...identity, focused, enabled, checked };
}

function decodeDescribedEditableNode(dec: Decoder): DescribedEditableNode {
  const state = decodeDescribedIdentityStateNode(dec);
  const editable = dec.bool();
  return { ...state, editable };
}

/** The M68 checked vocabulary (a four-way word, never an Option): the
 * postcard unit-variant index maps onto the schema's words. */
function decodeCheckedState(dec: Decoder): CheckedState {
  const variant = dec.u32();
  if (variant === 0) return "not_checkable";
  if (variant === 1) return "unchecked";
  if (variant === 2) return "checked";
  if (variant === 3) return "mixed";
  throw new Error(`unknown checked-state variant ${variant}`);
}

function decodeEventKind(dec: Decoder): EventKind {
  const variant = dec.u32();
  if (variant === EventKindV1.TreeChanged) return "tree_changed";
  if (variant === EventKindV1.FramePresented) return "frame_presented";
  if (variant === EventKindV1.Log) return "log";
  throw new Error(`unknown event-kind variant ${variant}`);
}

function decodeEventV1(dec: Decoder): EventV1 {
  const variant = dec.u32();
  switch (variant) {
    case 0: {
      const seq = dec.u64n();
      return { kind: "tree_changed", seq };
    }
    case 1: {
      const seq = dec.u64n();
      const hash = dec.u64n();
      return { kind: "frame_presented", seq, hash };
    }
    case 2: {
      const record = dec.str();
      return { kind: "log", record };
    }
    case 3: {
      // The m20 record's named event: the node and its post-action
      // tri-state — the subscription answers instead of a tree poll.
      const node = decodeNodeKey(dec);
      const checked = decodeCheckedState(dec);
      return { kind: "state_change", node, checked };
    }
    default:
      throw new Error(`unknown event variant ${variant}`);
  }
}

function decodeAdapterInfo(dec: Decoder): {
  name: string;
  framework: string;
  framework_version: string;
  caps: CapsV1;
} {
  const name = dec.str();
  const framework = dec.str();
  const framework_version = dec.str();
  const caps = {
    tree_update: dec.bool(),
    logical_snapshot: dec.bool(),
    input: dec.bool(),
    last_frame: dec.bool(),
    render_frame: dec.bool(),
    clock: dec.bool(),
  };
  return { name, framework, framework_version, caps };
}

function decodeNodeKey(dec: Decoder): NodeKey {
  const variant = dec.u32();
  switch (variant) {
    case NodeKeyV1.AccessKit: {
      // The 16-byte TreeId renders as a hex string in JSON (bytes have no
      // JSON form); encodeNodeKey accepts both and re-hexes strings.
      const tree = toHex(dec.raw(16));
      const node = dec.u64n();
      return { kind: "accesskit", tree, node };
    }
    case NodeKeyV1.Logical: {
      const adapter = dec.str();
      const id = dec.u64n();
      return { kind: "logical", adapter, id };
    }
    default:
      throw new Error(`unknown NodeKey variant ${variant}`);
  }
}

/** §8.2 set read row (M30) / §8.3 hit row (M32): one match of a
 * `ResolveAll` — or the node under a `HitTest` point — the same facts
 * `Resolved` carries, usable directly as an `action` node. */
function decodeResolvedMatch(dec: Decoder): ResolvedMatch {
  const node = decodeNodeKey(dec);
  const generation = dec.u32();
  const rect = dec.optionTag()
    ? ([dec.f64(), dec.f64(), dec.f64(), dec.f64()] as [number, number, number, number])
    : null;
  return { node, generation, rect };
}

function decodeDescribedNode(dec: Decoder): DescribedNode {
  const node = decodeNodeKey(dec);
  const generation = dec.u32();
  const role = dec.str();
  const name = dec.optionTag() ? dec.str() : null;
  const value = dec.optionTag() ? dec.str() : null;
  const bounds = dec.optionTag()
    ? ([dec.f64(), dec.f64(), dec.f64(), dec.f64()] as [number, number, number, number])
    : null;
  return { node, generation, role, name, value, bounds };
}

function decodeSnapshotNode(dec: Decoder): SnapshotNodeV1 {
  const key = decodeNodeKey(dec);
  const role = dec.str();
  const name = dec.optionTag() ? dec.str() : null;
  const value = dec.optionTag() ? dec.str() : null;
  const bounds = dec.optionTag()
    ? ([dec.f64(), dec.f64(), dec.f64(), dec.f64()] as [number, number, number, number])
    : null;
  const children = dec.u32();
  return { key, role, name, value, bounds, children };
}

/** Map a decoded error response onto a typed rejection (§7). */
export function isRejected(resp: GwpResponseT, code?: keyof typeof ErrorCode): boolean {
  return resp.kind === "error" && (code === undefined || resp.code === ErrorCode[code]);
}

export { ErrorCode };
