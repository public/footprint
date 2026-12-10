// footprint's pi extension: record what the agent does, live, as `fp hook` does for Claude
// Code. It forwards pi's lifecycle events to `fp hook --pi`, which keeps the records in
// footprint's database. Nothing here prints, blocks the agent beyond one short command, or
// fails a session: a missing `fp` and every error are ignored.
//
// Install it by putting this directory (or a symlink to it) in `~/.pi/agent/extensions/`, and
// `fp` on PATH (`cargo install --path .`). `FOOTPRINT_BIN` names another `fp`, and
// `FOOTPRINT_DIR` footprint's data directory (otherwise `$XDG_DATA_HOME/footprint`, else
// `~/.local/share/footprint`).

import { spawn } from "node:child_process";

const BIN = process.env.FOOTPRINT_BIN || "fp";
const DIR = process.env.FOOTPRINT_DIR;
const TIMEOUT_MS = Number(process.env.FOOTPRINT_HOOK_TIMEOUT_MS) || 10_000;

export default function footprint(pi) {
  let session = "";
  let cwd = "";
  let model;
  let taskOpen = false;
  // Hook calls run one at a time, in event order: `fp hook` keeps a session's state in a file
  // and reads the working tree, so two must not overlap.
  let queue = Promise.resolve();

  function send(event, extra = {}) {
    if (!session) return queue;
    const payload = { event, session_id: session, cwd, ...extra };
    // The session's model is the fallback; a call can name another (a subagent, a switch).
    if (model && payload.model === undefined) payload.model = model;
    queue = queue.then(() => run(payload)).catch(() => {});
    return queue;
  }

  pi.on("session_start", (event, ctx) => {
    session = ctx.sessionManager.getSessionId();
    cwd = ctx.cwd;
    // pi starts with no model when none is configured, or before a provider extension has
    // chosen one; the calls' own model still reaches the tokens records.
    model = ctx.model?.id === "unknown" ? undefined : ctx.model?.id;
    taskOpen = false;
    void send("session_start", { reason: event.reason });
  });

  pi.on("model_select", (event) => {
    model = event.model?.id || model;
  });

  pi.on("before_agent_start", (event, ctx) => {
    if (event.messageType !== "user") return;
    cwd = ctx.cwd;
    // A prompt queued while the agent was busy starts a task before the last one settles:
    // close the open task first, as Claude Code's Stop hook would have.
    if (taskOpen) void send("agent_settled", { queued: true });
    taskOpen = true;
    void send("before_agent_start", { message_type: "user" });
  });

  pi.on("tool_result", (event) => {
    void send("tool_result", {
      tool_name: event.toolName,
      tool_input: event.input,
      tool_result: event.content,
      is_error: event.isError === true,
    });
  });

  pi.on("turn_end", (event) => {
    const message = event.message || {};
    const usage = message.usage;
    if (!usage) return;
    void send("turn_end", { model: message.model || model, usage });
  });

  pi.on("agent_settled", () => {
    if (!taskOpen) return;
    taskOpen = false;
    void send("agent_settled", {});
  });

  pi.on("session_shutdown", () => {
    if (!session) return;
    if (taskOpen) taskOpen = false;
    return send("session_shutdown", {});
  });
}

// Run `fp hook --pi` with one payload on standard input. Never rejects, never writes anything,
// and never waits longer than TIMEOUT_MS.
function run(payload) {
  return new Promise((resolve) => {
    let child;
    try {
      const args = ["hook", "--pi"];
      if (DIR) args.push("--dir", DIR);
      child = spawn(BIN, args, {
        stdio: ["pipe", "ignore", "ignore"],
        windowsHide: true,
      });
    } catch {
      resolve();
      return;
    }
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      resolve();
    };
    const timer = setTimeout(() => {
      try {
        child.kill("SIGKILL");
      } catch {}
      finish();
    }, TIMEOUT_MS);
    child.on("error", finish);
    child.on("close", finish);
    child.stdin.on("error", () => {});
    try {
      child.stdin.end(JSON.stringify(payload));
    } catch {
      try {
        child.kill("SIGKILL");
      } catch {}
    }
  });
}
