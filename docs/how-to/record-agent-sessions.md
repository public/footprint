# Record agent sessions as they happen

`fp hook` turns Claude Code hook calls into the same records, adding what
transcripts lack: the commit and dirty state when each task began, and the
files each task changed. It prints nothing, always exits 0, and takes about
20 ms. Records go to a SQLite database, `~/.local/share/footprint/footprint.db`
([the record format](../reference/events.md); `fp db stats`, `fp db export`, or plain SQL). `fp db branches
[--by-issue]` says what agents spent on each branch, or each issue (`[beads] branch` in [configuration.md](../reference/configuration.md)):
model calls, tokens and edits, each charged to the branch its task was editing then. `fp db
models` says the same per model, as main agent and as subagents. To turn it on
for every session, add to `~/.claude/settings.json`:

```json
{
  "hooks": {
    "SessionStart":     [{ "hooks": [{ "type": "command", "command": "fp hook" }] }],
    "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "fp hook" }] }],
    "PostToolUse":      [{ "matcher": "*", "hooks": [{ "type": "command", "command": "fp hook" }] }],
    "Stop":             [{ "hooks": [{ "type": "command", "command": "fp hook" }] }],
    "SessionEnd":       [{ "hooks": [{ "type": "command", "command": "fp hook" }] }]
  }
}
```
