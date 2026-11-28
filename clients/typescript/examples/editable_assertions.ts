/**
 * The editable-assertion vocabulary's consumer demo (m28's deferred
 * half's other-language face — the Rust seam's `expect_editable` /
 * `expect_readonly` rows mirrored on the TypeScript client, the m75
 * one-milestone-per-surface pattern carried to the effective-editable
 * fact): the M28 effective fact demanded as the one word the pair
 * speaks — a button answering read-only by the role rules (the flag is
 * never read alone), the pair-member spelling riding `expectReadonly()`,
 * and the typed expiry naming `be editable` and the fact the last
 * evaluation found.
 *
 * ```text
 * npm run example:editable
 * # spawns the Rust demo app, then prints the effective fact asserted on
 * # entry (the Email input answers editable, the role-rule read-only
 * # buttons answer readonly), the inverted word, and the typed timeout
 * # naming the state word
 * ```
 *
 * The Rust-side mirror of this conversation is `cargo run -p
 * guiwright-driver --example wire_client_editable`.
 */

import { spawn } from "node:child_process";
import { dirname, resolve as resolvePath } from "node:path";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";

import { GwpClient, GwpWaitTimeout } from "../src/client.ts";

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolvePath(here, "..", "..", "..");

/** Spawn the Rust demo app; resolve when it prints `GWP_TCP_ADDR=`. */
async function startDemoApp(): Promise<{ addr: string; stop: () => void }> {
  const child = spawn(
    "cargo",
    ["run", "-p", "guiwright-driver", "--example", "gwp_demo_app", "--", "--port", "0"],
    { cwd: repoRoot, stdio: ["ignore", "pipe", "inherit"] },
  );
  const addr = await new Promise<string>((resolveAddr, reject) => {
    let buffer = "";
    const timer = setTimeout(
      () => reject(new Error("demo app did not print GWP_TCP_ADDR= within 120 s")),
      120_000,
    );
    child.stdout.on("data", (chunk) => {
      buffer += chunk.toString();
      const line = buffer.split("\n").find((l) => l.startsWith("GWP_TCP_ADDR="));
      if (line) {
        clearTimeout(timer);
        resolveAddr(line.trim().slice("GWP_TCP_ADDR=".length));
      }
    });
    child.on("exit", (code) => {
      clearTimeout(timer);
      reject(new Error(`demo app exited early with ${code}`));
    });
  });
  return { addr, stop: () => child.kill("SIGTERM") };
}

const demo = await startDemoApp();
try {
  const client = await GwpClient.connectTcp(demo.addr);
  await client.handshake("ts-editable-demo/0.1");

  // The effective fact asserted on entry: the demo's Email input
  // carries no read-only flag — the satisfying row carries the fact
  // beside the m68 identity-state row (the dump-row rule).
  const editable = await client.expectEditable(
    { kind: "role", role: "TextInput", name: { text: "Email", exact: true, ignore_case: true } },
    true,
  );
  console.log(`expectEditable(Email, editable) — editable ${editable.editable} enabled ${editable.enabled}`);

  // The effective fact folds the role rules: a button carries no
  // read-only flag yet answers read-only (the M28 rule — a button has
  // no editable value), the pair-member spelling riding the same fact.
  const readonly = await client.expectReadonly(
    { kind: "role", role: "Button", name: { text: "Save", exact: true, ignore_case: true } },
  );
  console.log(`expectReadonly(Save) — editable ${readonly.editable} checked ${readonly.checked}`);

  // The inverted word answers through the same row kind (one evaluator,
  // two words — the pair's spellings).
  const inverted = await client.expectEditable(
    { kind: "role", role: "Button", name: { text: "Save", exact: true, ignore_case: true } },
    false,
  );
  console.log(`expectEditable(Save, readonly) — editable ${inverted.editable}`);

  // The set read: the walk's rows carry the fact per match, document
  // order (the m30 snapshot semantics — an empty set answers empty).
  const walk = await client.describeAllEditable({ kind: "role", role: "TextInput", name: null });
  console.log(`describeAllEditable(TextInput) — ${walk.length} row(s): ${walk.map((row) => `${row.name} editable=${row.editable}`).join(", ")}`);

  // A spent budget rejects with the typed timeout — `be editable`, the
  // locator, the fact the last evaluation found — and the door survives
  // it (the debugging tool outlives its failures).
  try {
    await client.expectEditable(
      { kind: "role", role: "TextInput", name: { text: "Email", exact: true, ignore_case: true } },
      false,
      200,
    );
    assert.fail("the wrong demand must expire");
  } catch (err) {
    assert.ok(err instanceof GwpWaitTimeout, "the typed assertion timeout");
    const timeout = err as GwpWaitTimeout;
    console.log(`expectEditable(Email, readonly) — expired: ${timeout.message}`);
  }
  await client.ping();
  console.log("✓ bye — the editable assertions green (TypeScript → Rust over TCP)");

  await client.close();
} finally {
  demo.stop();
}
