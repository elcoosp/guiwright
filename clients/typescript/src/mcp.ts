#!/usr/bin/env node
/**
 * `guiwright-mcp` — the MCP server over `@guiwright/gwp` (proposal R3,
 * docs/product/proposal.html §8): an agent-facing surface over the same
 * GWP session a human drives from the REPL or a TS suite. One MCP
 * server, one GWP connection, zero dependencies (JSON-RPC 2.0 over
 * stdio, newline-delimited — the MCP stdio transport).
 *
 * The loop it exists for: an agent edits GUI code, then drives the live
 * app through these tools (snapshot → act → expect → screenshot/trace)
 * and verifies its own edit with a `gwtrace` archive as proof.
 *
 * Run it:
 *   guiwright-mcp                      # env GUIWRIGHT_TCP / GUIWRIGHT_WS auto-connects
 *   echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}' | guiwright-mcp
 *
 * Importing this module never starts the server (the build gate loads
 * every shipped module); the stdio loop starts only when the file is
 * the process entry point.
 */

import { createInterface } from "node:readline";
import { pathToFileURL } from "node:url";
import { GwpClient, getByRole, getByText, type Selector } from "./client.ts";

/** The structural slice of `GwpClient` the MCP surface rides — the seam
 * tests inject a fake through (no socket needed to pin the protocol). */
export interface McpClient {
  handshake(agent?: string): Promise<unknown>;
  treeDump(): Promise<{ tree_seq: number; node_count: number; focus: unknown; nodes: unknown[] }>;
  describeAll(selector: Selector): Promise<unknown[]>;
  resolve(selector: Selector, timeoutMs?: number): Promise<{ node: never; generation: number }>;
  action(node: never, generation: number, action: unknown, timeoutMs?: number): Promise<unknown>;
  expectText(selector: Selector, expected: unknown, timeoutMs?: number): Promise<unknown>;
  screenshotWindow(): Promise<{ png: Uint8Array; width: number; height: number }>;
  traceStart(opts?: { test: string; dir: string | null }): Promise<void>;
  traceStop(): Promise<unknown>;
  close(): Promise<void>;
}

export interface McpDeps {
  /** Connect (+ handshake) a fresh client for an address. */
  connect: (addr: { tcp?: string; ws?: string }) => Promise<McpClient>;
  /** Env-default address used when a tool runs before `guiwright_connect`. */
  envAddr?: { tcp?: string; ws?: string };
}

const SERVER_INFO = { name: "guiwright-mcp", version: "1.0.0" };
const PROTOCOL_VERSION = "2025-06-18";

interface ToolDef {
  name: string;
  description: string;
  inputSchema: Record<string, unknown>;
}

const selProps = {
  role: { type: "string", description: "AccessKit role Debug name, e.g. Button, TextInput (for role-based tools)" },
  name: { type: "string", description: "Accessible name probe (substring, case-insensitive)" },
  text: { type: "string", description: "Text probe — the node's label-or-value text" },
} as const;

export const TOOLS: ToolDef[] = [
  {
    name: "guiwright_connect",
    description:
      "Connect to a running Guiwright session server (GWP over TCP or WebSocket) and handshake. " +
      "The app under test must serve its door first (e.g. GUIWRIGHT_DRIVER=tcp://127.0.0.1:41234 ./my-app).",
    inputSchema: {
      type: "object",
      properties: {
        tcp: { type: "string", description: "TCP address host:port, e.g. 127.0.0.1:41234" },
        ws: { type: "string", description: "WebSocket URL, e.g. ws://127.0.0.1:41234" },
      },
    },
  },
  {
    name: "guiwright_disconnect",
    description: "Close the current Guiwright session connection.",
    inputSchema: { type: "object", properties: {} },
  },
  {
    name: "guiwright_snapshot",
    description:
      "Dump the app's whole accessibility tree as rows (role, accessible name, value, bounds). " +
      "Start here to see what an agent can act on.",
    inputSchema: { type: "object", properties: {} },
  },
  {
    name: "guiwright_describe",
    description:
      "Resolve every node matching a role+name or text probe and return their facts " +
      "(role, name, value, bounds, generation). The read-only counterpart of click/fill.",
    inputSchema: { type: "object", properties: { ...selProps } },
  },
  {
    name: "guiwright_click",
    description: "Click the node matching role+name (strict-mode resolved, auto-waited).",
    inputSchema: {
      type: "object",
      required: ["role", "name"],
      properties: { role: selProps.role, name: selProps.name },
    },
  },
  {
    name: "guiwright_fill",
    description: "Set the value of the input matching role+name (the SetValue action, auto-waited).",
    inputSchema: {
      type: "object",
      required: ["role", "name", "text"],
      properties: { role: selProps.role, name: selProps.name, text: { type: "string" } },
    },
  },
  {
    name: "guiwright_press",
    description: "Press a key on the node matching role+name (or the focused node when omitted).",
    inputSchema: {
      type: "object",
      required: ["key"],
      properties: {
        role: selProps.role,
        name: selProps.name,
        key: { type: "string", description: "Key name, e.g. Enter, Tab, a" },
      },
    },
  },
  {
    name: "guiwright_expect_text",
    description:
      "Wait (retry-until-timeout, event-driven — no sleeps) until a node matching the text " +
      "probe carries the expected text. Times out with the last-seen state named.",
    inputSchema: {
      type: "object",
      required: ["text", "expected"],
      properties: {
        text: selProps.text,
        expected: { type: "string" },
        timeout_ms: { type: "number", description: "Deadline in ms (default 5000)" },
      },
    },
  },
  {
    name: "guiwright_screenshot",
    description: "Capture the current window frame as a PNG image.",
    inputSchema: { type: "object", properties: {} },
  },
  {
    name: "guiwright_trace_start",
    description: "Start recording a gwtrace archive on the session (the proof bundle for a verified edit).",
    inputSchema: {
      type: "object",
      properties: {
        test: { type: "string", description: "Trace test name (default: agent-run)" },
        dir: { type: "string", description: "Archive directory (default: driver-side)" },
      },
    },
  },
  {
    name: "guiwright_trace_stop",
    description: "Stop recording and return the finalized archive path + recorder stats.",
    inputSchema: { type: "object", properties: {} },
  },
];

type JsonRpcId = string | number | null;

function result(id: JsonRpcId, value: unknown): Record<string, unknown> {
  return { jsonrpc: "2.0", id, result: value };
}

function rpcError(id: JsonRpcId, code: number, message: string): Record<string, unknown> {
  return { jsonrpc: "2.0", id, error: { code, message } };
}

function textContent(value: unknown): Record<string, unknown>[] {
  const text = typeof value === "string" ? value : JSON.stringify(value, null, 2);
  return [{ type: "text", text }];
}

function toolError(message: string): Record<string, unknown> {
  return { content: [{ type: "text", text: message }], isError: true };
}

function argStr(args: Record<string, unknown>, key: string): string | undefined {
  const v = args[key];
  return typeof v === "string" ? v : undefined;
}

function selectorFor(args: Record<string, unknown>): Selector {
  const role = argStr(args, "role");
  if (role !== undefined) return getByRole(role, { name: argStr(args, "name") });
  const text = argStr(args, "text");
  if (text !== undefined) return getByText(text);
  throw new Error("a role (for role tools) or a text probe is required");
}

/** The MCP handler: one JSON-RPC message in, one response (or null for
 * notifications) out. `handle` never throws — transport-level failures
 * are JSON-RPC errors, tool failures are `isError` tool results. */
export class GuiwrightMcp {
  private client: McpClient | null = null;
  private readonly deps: McpDeps;

  constructor(deps: McpDeps) {
    this.deps = deps;
  }

  private async ensureClient(): Promise<McpClient> {
    if (this.client) return this.client;
    const addr = this.deps.envAddr;
    if (!addr?.tcp && !addr?.ws) {
      throw new Error(
        "not connected — call guiwright_connect {tcp} or {ws} first (or set GUIWRIGHT_TCP/GUIWRIGHT_WS)",
      );
    }
    this.client = await this.deps.connect(addr);
    return this.client;
  }

  async handle(msg: Record<string, unknown>): Promise<Record<string, unknown> | null> {
    const id = (msg.id ?? null) as JsonRpcId;
    const method = typeof msg.method === "string" ? msg.method : "";
    const params = (msg.params ?? {}) as Record<string, unknown>;
    try {
      switch (method) {
        case "initialize":
          return result(id, {
            protocolVersion: PROTOCOL_VERSION,
            capabilities: { tools: {} },
            serverInfo: SERVER_INFO,
          });
        case "ping":
          return result(id, {});
        case "tools/list":
          return result(id, { tools: TOOLS });
        case "tools/call":
          return result(id, await this.callTool(String(params.name ?? ""), (params.arguments ?? {}) as Record<string, unknown>));
        default:
          // Notifications (no id) never get a response; unknown requests do.
          if (msg.id === undefined) return null;
          return rpcError(id, -32601, `method not found: ${method}`);
      }
    } catch (err) {
      if (msg.id === undefined) return null;
      return rpcError(id, -32603, err instanceof Error ? err.message : String(err));
    }
  }

  private async callTool(name: string, args: Record<string, unknown>): Promise<Record<string, unknown>> {
    try {
      switch (name) {
        case "guiwright_connect": {
          const tcp = argStr(args, "tcp");
          const ws = argStr(args, "ws");
          if (!tcp && !ws) return toolError("guiwright_connect needs {tcp} or {ws}");
          this.client = await this.deps.connect({ tcp, ws });
          const welcome = await this.client.handshake("guiwright-mcp");
          return { content: textContent({ connected: true, welcome }) };
        }
        case "guiwright_disconnect": {
          const client = this.client;
          this.client = null;
          await client?.close().catch(() => undefined);
          return { content: textContent({ connected: false }) };
        }
        case "guiwright_snapshot": {
          const client = await this.ensureClient();
          const dump = await client.treeDump();
          const rows = (dump.nodes as Record<string, unknown>[]).map((n) => ({
            role: n.role,
            name: n.name ?? null,
            value: n.value ?? null,
            bounds: n.bounds ?? null,
          }));
          return { content: textContent({ tree_seq: dump.tree_seq, node_count: dump.node_count, rows }) };
        }
        case "guiwright_describe": {
          const client = await this.ensureClient();
          const rows = await client.describeAll(selectorFor(args));
          return { content: textContent(rows) };
        }
        case "guiwright_click":
        case "guiwright_fill":
        case "guiwright_press": {
          const client = await this.ensureClient();
          const resolved = await client.resolve(selectorFor(args));
          const action =
            name === "guiwright_click"
              ? { kind: "click" }
              : name === "guiwright_fill"
                ? { kind: "set_value", text: argStr(args, "text") ?? "" }
                : { kind: "press", key: argStr(args, "key") ?? "", modifiers: [] };
          if (name === "guiwright_fill" && argStr(args, "text") === undefined) {
            return toolError("guiwright_fill needs {text}");
          }
          if (name === "guiwright_press" && !argStr(args, "key")) {
            return toolError("guiwright_press needs {key}");
          }
          const done = await client.action(resolved.node, resolved.generation, action);
          return { content: textContent({ action: name, done }) };
        }
        case "guiwright_expect_text": {
          const client = await this.ensureClient();
          const text = argStr(args, "text") ?? "";
          const expected = argStr(args, "expected") ?? "";
          const timeout = typeof args.timeout_ms === "number" ? args.timeout_ms : 5000;
          const node = await client.expectText(getByText(text), { text: expected, exact: false, ignore_case: true }, timeout);
          return { content: textContent({ satisfied: true, node }) };
        }
        case "guiwright_screenshot": {
          const client = await this.ensureClient();
          const shot = await client.screenshotWindow();
          return {
            content: [
              { type: "image", data: Buffer.from(shot.png).toString("base64"), mimeType: "image/png" },
              { type: "text", text: `${shot.width}x${shot.height} PNG` },
            ],
          };
        }
        case "guiwright_trace_start": {
          const client = await this.ensureClient();
          await client.traceStart({ test: argStr(args, "test") ?? "agent-run", dir: argStr(args, "dir") ?? null });
          return { content: textContent({ recording: true }) };
        }
        case "guiwright_trace_stop": {
          const client = await this.ensureClient();
          const info = await client.traceStop();
          return { content: textContent({ recording: false, trace: info }) };
        }
        default:
          return toolError(`unknown tool: ${name} — call tools/list`);
      }
    } catch (err) {
      return toolError(err instanceof Error ? err.message : String(err));
    }
  }
}

const defaultDeps: McpDeps = {
  connect: async (addr) => {
    const client = addr.ws
      ? await GwpClient.connectWs(addr.ws)
      : await GwpClient.connectTcp(addr.tcp ?? "");
    return client as unknown as McpClient;
  },
  envAddr: {
    tcp: process.env.GUIWRIGHT_TCP || undefined,
    ws: process.env.GUIWRIGHT_WS || undefined,
  },
};

/** The stdio loop: newline-delimited JSON-RPC, one response per line. */
export async function serveStdio(deps: McpDeps = defaultDeps): Promise<void> {
  const server = new GuiwrightMcp(deps);
  const rl = createInterface({ input: process.stdin });
  for await (const line of rl) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    let msg: Record<string, unknown>;
    try {
      msg = JSON.parse(trimmed) as Record<string, unknown>;
    } catch {
      process.stdout.write(`${JSON.stringify(rpcError(null, -32700, "parse error"))}\n`);
      continue;
    }
    const resp = await server.handle(msg);
    if (resp !== null) process.stdout.write(`${JSON.stringify(resp)}\n`);
  }
}

// Entry-point guard: importing this module (the build gate does) must
// never start the loop.
const isEntry =
  process.argv[1] !== undefined && import.meta.url === pathToFileURL(process.argv[1]).href;
if (isEntry) {
  await serveStdio();
}
