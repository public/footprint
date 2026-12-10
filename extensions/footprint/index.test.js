// The extension's own half of the record: each pi event becomes the `fp hook --pi` payload
// `src/mine/pi_hook.rs` reads. Run with `node --test extensions/footprint/index.test.js`.

import assert from "node:assert/strict";
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

function fakeFp(dir) {
  const log = join(dir, "payloads.jsonl");
  writeFileSync(log, "");
  const bin = join(dir, "fp");
  writeFileSync(bin, `#!/bin/sh\ncat >> '${log}'\nprintf '\\n' >> '${log}'\n`);
  chmodSync(bin, 0o755);
  return { bin, log };
}

async function waitFor(lines, log) {
  for (let i = 0; i < 200; i++) {
    const got = readFileSync(log, "utf8").trim().split("\n").filter(Boolean);
    if (got.length >= lines) return got.map((l) => JSON.parse(l));
    await new Promise((r) => setTimeout(r, 10));
  }
  throw new Error(`only ${readFileSync(log, "utf8")} arrived`);
}

test("the extension forwards pi's events as fp hook --pi payloads", async () => {
  const dir = mkdtempSync(join(tmpdir(), "fp-pi-ext-"));
  const { bin, log } = fakeFp(dir);
  process.env.FOOTPRINT_BIN = bin;
  process.env.FOOTPRINT_DIR = join(dir, "store");
  const { default: footprint } = await import("./index.js");

  const handlers = {};
  const pi = { on: (name, fn) => (handlers[name] = fn) };
  footprint(pi);
  const ctx = {
    cwd: "/work/repo",
    model: { id: "deepseek-v4.1-flash" },
    sessionManager: { getSessionId: () => "s1" },
  };
  handlers.session_start({ reason: "startup" }, ctx);
  handlers.before_agent_start({ messageType: "user", prompt: "x" }, ctx);
  handlers.tool_result(
    {
      toolName: "read",
      input: { path: "/work/repo/a.rs", offset: null, limit: null },
      content: [{ type: "text", text: "fn a() {}\n" }],
      isError: false,
    },
    ctx,
  );
  handlers.turn_end(
    {
      message: {
        model: "another-model",
        usage: { input: 10, cacheRead: 20, cacheWrite: 3, output: 4, totalTokens: 37 },
      },
    },
    ctx,
  );
  handlers.agent_settled({ aborted: false }, ctx);
  handlers.session_shutdown({ reason: "quit" }, ctx);

  const payloads = await waitFor(6, log);
  rmSync(dir, { recursive: true, force: true });
  assert.deepEqual(
    payloads.map((p) => p.event),
    [
      "session_start",
      "before_agent_start",
      "tool_result",
      "turn_end",
      "agent_settled",
      "session_shutdown",
    ],
  );
  for (const p of payloads) {
    assert.equal(p.session_id, "s1");
    assert.equal(p.cwd, "/work/repo");
  }
  // The session's model is the fallback; a call's own model wins.
  assert.equal(payloads[0].model, "deepseek-v4.1-flash");
  assert.equal(payloads[3].model, "another-model");
  assert.equal(payloads[0].reason, "startup");
  assert.equal(payloads[1].message_type, "user");
  assert.deepEqual(payloads[2].tool_input, { path: "/work/repo/a.rs", offset: null, limit: null });
  assert.deepEqual(payloads[2].tool_result, [{ type: "text", text: "fn a() {}\n" }]);
  assert.equal(payloads[2].is_error, false);
  assert.deepEqual(payloads[3].usage, {
    input: 10,
    cacheRead: 20,
    cacheWrite: 3,
    output: 4,
    totalTokens: 37,
  });
});

test("nothing reaches the agent when fp is missing or the event is odd", async () => {
  const dir = mkdtempSync(join(tmpdir(), "fp-pi-ext-bad-"));
  process.env.FOOTPRINT_BIN = join(dir, "no-such-fp");
  const { default: footprint } = await import("./index.js?bad");
  const handlers = {};
  footprint({ on: (name, fn) => (handlers[name] = fn) });
  const ctx = {
    cwd: dir,
    model: undefined,
    sessionManager: { getSessionId: () => "s2" },
  };
  handlers.session_start({}, ctx);
  handlers.tool_result({}, ctx);
  handlers.turn_end({ message: {} }, ctx);
  handlers.session_shutdown({}, {});
  // The queue settles without throwing or printing; there is nothing to await but its end.
  await new Promise((r) => setTimeout(r, 100));
  rmSync(dir, { recursive: true, force: true });
});
