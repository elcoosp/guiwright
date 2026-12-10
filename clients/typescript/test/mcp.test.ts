// The MCP surface (proposal R3): JSON-RPC over stdio against a fake
// GWP client injected through the seam — initialize/tools surface, the
// connect → snapshot → click → expect → trace loop an agent runs to
// verify its own GUI edit, and the honest not-connected error.

import { test } from "node:test";
import assert from "node:assert/strict";
import { GuiwrightMcp, TOOLS, type McpClient } from "../src/mcp.ts";

function fakeClient(): McpClient & { calls: string[] } {
  const calls: string[] = [];
  return {
    calls,
    async handshake() {
      calls.push("handshake");
      return { proto_version: 1, session_id: "s1" };
    },
    async treeDump() {
      calls.push("treeDump");
      return {
        tree_seq: 3,
        node_count: 2,
        focus: null,
        nodes: [
          { role: "Button", name: "Save", value: null, bounds: [0, 0, 10, 10] },
          { role: "TextInput", name: "Email", value: "", bounds: null },
        ],
      };
    },
    async describeAll() {
      calls.push("describeAll");
      return [{ node: 2, generation: 3, role: "Button", name: "Save", value: null, bounds: [0, 0, 10, 10] }];
    },
    async resolve() {
      calls.push("resolve");
      return { node: 2 as never, generation: 3 };
    },
    async action(_node, _generation, action) {
      calls.push(`action:${JSON.stringify(action)}`);
      return { frame_seq: 7, detail: "clicked" };
    },
    async expectText() {
      calls.push("expectText");
      return { node: 4, generation: 3, role: "StaticText", name: "Saved", value: null, bounds: null };
    },
    async screenshotWindow() {
      calls.push("screenshotWindow");
      return { png: new Uint8Array([137, 80, 78, 71]), width: 2, height: 2 };
    },
    async traceStart() {
      calls.push("traceStart");
    },
    async traceStop() {
      calls.push("traceStop");
      return { path: "agent-run.zip", events: 5, frames: 2, records_dropped: 0, archive_bytes: 10 };
    },
    async close() {
      calls.push("close");
    },
  } as McpClient & { calls: string[] };
}

function serverWith(fake: McpClient) {
  return new GuiwrightMcp({ connect: async () => fake });
}

async function rpc(
  server: GuiwrightMcp,
  method: string,
  params: Record<string, unknown> = {},
  id: number | undefined = 1,
) {
  const msg: Record<string, unknown> = { jsonrpc: "2.0", method, params };
  if (id !== undefined) msg.id = id;
  const resp = await server.handle(msg);
  return resp as { result?: any; error?: any };
}

test("initialize answers protocol + serverInfo; notifications stay silent", async () => {
  const server = serverWith(fakeClient());
  const resp = await rpc(server, "initialize");
  assert.equal(resp.result.protocolVersion, "2025-06-18");
  assert.equal(resp.result.serverInfo.name, "guiwright-mcp");
  assert.equal(await server.handle({ jsonrpc: "2.0", method: "notifications/initialized" }), null);
});

test("tools/list exposes the agent loop surface", async () => {
  const server = serverWith(fakeClient());
  const resp = await rpc(server, "tools/list");
  const names = resp.result.tools.map((t: any) => t.name);
  for (const want of [
    "guiwright_connect",
    "guiwright_snapshot",
    "guiwright_click",
    "guiwright_fill",
    "guiwright_expect_text",
    "guiwright_screenshot",
    "guiwright_trace_start",
    "guiwright_trace_stop",
  ]) {
    assert.ok(names.includes(want), `missing tool ${want}`);
  }
  assert.equal(TOOLS.length, names.length);
  for (const t of resp.result.tools) assert.equal(t.inputSchema.type, "object");
});

test("unknown method is a JSON-RPC error; unknown tool is a tool error", async () => {
  const server = serverWith(fakeClient());
  const resp = await rpc(server, "nope/method");
  assert.equal(resp.error.code, -32601);
  const bad = await rpc(server, "tools/call", { name: "guiwright_explode", arguments: {} });
  assert.equal(bad.result.isError, true);
});

test("snapshot before connect names the fix", async () => {
  const server = serverWith(fakeClient());
  const resp = await rpc(server, "tools/call", { name: "guiwright_snapshot", arguments: {} });
  assert.equal(resp.result.isError, true);
  assert.match(resp.result.content[0].text, /not connected/);
});

test("connect → snapshot → describe → click → fill → expect → trace loop", async () => {
  const fake = fakeClient();
  const server = serverWith(fake);
  const call = async (name: string, args: Record<string, unknown> = {}) =>
    (await rpc(server, "tools/call", { name, arguments: args })).result;

  const connected = await call("guiwright_connect", { tcp: "127.0.0.1:41234" });
  assert.match(connected.content[0].text, /"connected": true/);

  const snap = JSON.parse((await call("guiwright_snapshot")).content[0].text);
  assert.equal(snap.node_count, 2);
  assert.equal(snap.rows[0].name, "Save");

  const described = JSON.parse(
    (await call("guiwright_describe", { role: "Button", name: "Save" })).content[0].text,
  );
  assert.equal(described[0].role, "Button");

  const clicked = JSON.parse(
    (await call("guiwright_click", { role: "Button", name: "Save" })).content[0].text,
  );
  assert.equal(clicked.action, "guiwright_click");

  await call("guiwright_fill", { role: "TextInput", name: "Email", text: "a@b.c" });
  assert.ok(fake.calls.some((c) => c.includes('"set_value"')), fake.calls.join(","));

  const expected = await call("guiwright_expect_text", { text: "Saved", expected: "Saved", timeout_ms: 1000 });
  assert.match(expected.content[0].text, /"satisfied": true/);

  await call("guiwright_trace_start", { test: "agent-edit" });
  const stopped = JSON.parse((await call("guiwright_trace_stop")).content[0].text);
  assert.equal(stopped.trace.path, "agent-run.zip");

  const shot = await call("guiwright_screenshot");
  assert.equal(shot.content[0].type, "image");
  assert.equal(shot.content[0].mimeType, "image/png");
});
