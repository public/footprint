#!/usr/bin/env node
// SWE-rebench's trajectory parquet files to fp's step format (docs/research/29, note 29):
//
//     node convert-rebench.mjs OUT_DIR FILE.parquet...
//
// Writes OUT_DIR/steps.jsonl (one canonical step per line) and OUT_DIR/runs.jsonl (one run
// per line: task, configuration, model and OUTCOME). The steps never carry the outcome: the
// labellers read steps.jsonl only, so they cannot be shown whether a run passed.
//
// Needs `npm install hyparquet hyparquet-compressors` where the script is run from (there is
// no pyarrow on dev images).
import { asyncBufferFromFile, parquetReadObjects } from 'hyparquet';
import { compressors } from 'hyparquet-compressors';
import fs from 'node:fs';
import path from 'node:path';

const [outDir, ...files] = process.argv.slice(2);
if (!outDir || !files.length) { console.error('usage: convert-rebench.mjs OUT_DIR FILE.parquet...'); process.exit(2); }
fs.mkdirSync(outDir, { recursive: true });
const steps = fs.createWriteStream(path.join(outDir, 'steps.jsonl'));
const runs = fs.createWriteStream(path.join(outDir, 'runs.jsonl'));

const OUT = 400;    // characters of a result kept: its first half and its last, where summaries are
const THOUGHT = 1200; // characters of a thought kept
// A cut may split a surrogate pair; JSON can't carry the half.
const whole = (s) => s.toWellFormed();
const ends = (s) => whole(s.length > OUT ? s.slice(0, OUT / 2) + '\n…\n' + s.slice(-OUT / 2) : s);
const clip = (s, n) => (typeof s === 'string' ? whole(s.length > n ? s.slice(0, n) : s) : '');
const asText = (c) => (typeof c === 'string' ? c : c == null ? '' : JSON.stringify(c));

// bash -lc 'cmd' wrappers (codex) and argv arrays
function command(v) {
  if (Array.isArray(v)) v = v.length >= 3 && /sh$/.test(v[0]) && /^-\w*c$/.test(v[1]) ? v[2] : v.join(' ');
  if (typeof v !== 'string') return '';
  const m = v.match(/^(?:\/\S*\/)?(?:ba)?sh\s+-\w*c\s+(['"])([\s\S]*)\1\s*$/);
  return m ? m[2] : v;
}
const pathOf = (i) => i.file_path ?? i.path ?? i.file ?? i.FILE ?? i['--file'] ?? i.filename ?? '';

// A tool call to {tool, args}: tool is one of bash read edit write search glob list other.
function canon(scaffold, name, input) {
  const i = input && typeof input === 'object' ? input : {};
  const n = String(name || '');
  const lower = n.toLowerCase();
  switch (lower) {
    case 'bash': case 'shell': case 'bash_terminal': case 'execute_bash':
      return { tool: 'bash', args: { command: command(i.command ?? i.cmd) } };
    case 'read': case 'open': {
      const a = { path: pathOf(i) };
      const off = i.offset ?? i.line, lim = i.limit;
      if (typeof off === 'number') { a.start = off; if (typeof lim === 'number') a.end = off + lim - 1; }
      return { tool: 'read', args: a };
    }
    case 'goto': case 'scroll_down': case 'scroll_up':
      return i.command ? { tool: 'bash', args: { command: command(i.command) } } : { tool: 'read', args: { path: '' } };
    case 'edit': case 'replace': case 'create': case 'write': case 'delete': case 'multiedit': case 'notebookedit': {
      if (scaffold.startsWith('swelike') && typeof i.command === 'string')
        return { tool: 'edit', args: { path: (i.command.match(/--file\s+(\S+)/) || [])[1] || '' } };
      return { tool: lower === 'write' || lower === 'create' ? 'write' : 'edit', args: { path: pathOf(i) } };
    }
    case 'grep': return { tool: 'search', args: { pattern: asText(i.pattern), path: asText(i.path ?? '') } };
    case 'search_file': case 'search_dir': case 'find_file':
      return { tool: 'search', args: { pattern: asText(i.search_term ?? i.pattern ?? i.file_name ?? ''), path: asText(i.file ?? i.dir ?? '') } };
    case 'glob': return { tool: 'glob', args: { pattern: asText(i.pattern ?? i.globPattern ?? ''), path: asText(i.path ?? i.target_directory ?? '') } };
    case 'ls': case 'list': return { tool: 'list', args: { path: pathOf(i) } };
    case 'submit': return { tool: 'submit', args: {} };
    default:
      if (/^(edit|replace)\b/.test(n)) return { tool: 'edit', args: { path: (n.match(/--file\s+(\S+)/) || [])[1] || '' } };
      if (/^open\b/.test(n)) return { tool: 'read', args: { path: n.replace(/^open\s+/, '').replace(/<.*$/, '').trim() } };
      return { tool: 'other', args: {}, raw: clip(n, 120) };
  }
}

let nRuns = 0, nSteps = 0;
for (const f of files) {
  const file = await asyncBufferFromFile(f);
  const rows = await parquetReadObjects({ file, compressors,
    columns: ['trajectory_id', 'instance_id', 'repo', 'programming_language', 'agent_config_id', 'model', 'canonical_model', 'scaffold', 'run_index', 'resolved', 'exit_status', 'trajectory'] });
  for (const r of rows) {
    const t = JSON.parse(r.trajectory);
    const run = r.trajectory_id;
    runs.write(JSON.stringify({ run, task: r.instance_id, repo: r.repo, language: r.programming_language, config: r.agent_config_id,
      model: r.canonical_model || r.model, scaffold: r.scaffold, index: Number(r.run_index), resolved: Number(r.resolved) === 1,
      exit_status: r.exit_status, events: t.events.length, usage: t.usage }) + '\n');
    nRuns++;
    const results = new Map();
    for (const e of t.events) if (e.type === 'tool_result') results.set(e.tool_call_id, e);
    let n = 0;
    const put = (s) => { steps.write(JSON.stringify({ run, n: n++, ...s }) + '\n'); nSteps++; };
    for (const e of t.events) {
      switch (e.type) {
        case 'assistant_message': case 'assistant_analysis':
          if (asText(e.content).trim()) put({ kind: 'thought', text: clip(asText(e.content), THOUGHT) });
          break;
        case 'tool_call': {
          const c = canon(r.scaffold, e.tool, e.input);
          const res = results.get(e.tool_call_id);
          const out = res ? asText(res.content) : '';
          const s = { kind: 'call', tool: c.tool, args: c.args, out: ends(out), out_len: out.length,
            ok: res ? (res.status ? res.status === 'success' || res.status === 'completed' : null) : null,
            exit: typeof res?.exit_code === 'number' ? res.exit_code : null };
          if (c.raw) s.raw = c.raw;
          put(s);
          break;
        }
        case 'file_change':
          for (const ch of e.changes || []) put({ kind: 'call', tool: ch.kind === 'add' ? 'write' : 'edit', args: { path: ch.path }, out: '', out_len: 0, ok: e.status === 'completed', exit: null });
          break;
        case 'agent_step': // Junie: a named step with a text, no call and result
          put({ kind: 'call', tool: 'other', args: {}, raw: clip(e.name, 120), out: ends(asText(e.content)), out_len: asText(e.content).length, ok: null, exit: null });
          break;
        case 'final_message':
          put({ kind: 'final', text: clip(asText(e.content), THOUGHT) });
          break;
        default: break; // prompt, attempt_start/end, background_task, plan_update: not steps
      }
    }
  }
}
steps.end(); runs.end();
console.error(`${nRuns} runs, ${nSteps} steps`);
