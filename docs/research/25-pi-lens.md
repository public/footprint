# 25: pi-lens, and what fp can borrow from it

*Research note, 2026-12-19. Source: a full clone of
[apmantza/pi-lens](https://github.com/apmantza/pi-lens) (MIT) at `ef11c6456`, in
`~/src/third-party/apmantza-pi-lens`. Its README and `docs/` (`defect-shapes.md`,
`dispositions.md`, `features.md`), and its rule tree. No measurements yet. Testing its rules
against later fixes is fp-2bz.14, and its own pull requests are being collected as a twelfth
`*-text` project.*

**Question (Alex).** pi-lens checks agents' code as they write it. What does it do that fp
doesn't, what has evidence behind it, and what should fp take?

## What pi-lens is

pi-lens is an extension for the pi coding agent, also served over MCP. It checks each file the
agent writes, at the moment of the edit:

- **Checks.** Language servers, linters, type checkers and scanners run on the file, and an
  "impact cascade" re-checks the files that depend on it.
- **Rules.** It has about 480 ast-grep rules: 301 of its own and 184 copied from CodeRabbit
  (Apache-2.0). It also has about 170 tree-sitter queries. Each of its own 301 rules has a
  test file.
- **Code navigation.** Tools for LSP navigation, ranked identifier search and symbol reads, so
  that agents read less code.
- **Guards.** A read-before-edit guard refuses an edit to a file the agent hasn't read. An
  optional git guard holds `git commit` while blockers stand.

It is young and busy: 20,492 commits since 2026-03-22, 91% of them under its author's names.

Its rules are the usual lint catalogue: empty catches, deep nesting, long parameter lists,
floating promises, security smells. **Nothing in the repository measures whether a finding
predicts a defect.** Its tests check that each rule matches the code it should. They don't
check that the code it matches goes wrong more often. That is the gap fp fills, and fp-2bz.14
tests the rules against our eleven projects' later fixes and reviews.

Where its rules meet fp's findings:

- **Empty catch** is fp's swallowed errors. That finding is validated in all five projects of
  note 23 (size-controlled risk ratio 1.79).
- **Deep nesting** doesn't predict later fixes once size is held, in our data so far. fp keeps
  it as a metric and gives it no finding.
- **Long parameter list** is roughly interface degrees of freedom (fp-8sv.19). That metric is
  only just measured, and has no evidence yet.

## Delivery: what the agent sees

pi-lens's delivery is more worked out than its rules, and that is the part worth taking.

**Blocking and advisory are separate, and labelled.** A finding comes back in one of two ways.
A *blocker* comes back in the edit's tool result, with the offending line, under `🔴 STOP`.
Everything else is injected once at the end of the turn under `ℹ️ Advisory — no action required
this turn`. That turn-end text says it is "an automated check — not a user request". It holds
counts per file, not the findings themselves, and the agent can ask for the detail
(`lens_diagnostics mode=delta`). So the agent can tell which findings to act on, the advice
doesn't crowd its context, and it can't mistake advice for an order from the user.

**Delta by default.** The turn-end summary counts only warnings *this turn introduced*, so old
debt in a file doesn't become the agent's task. fp review already reports only what a change
adds (`src/review.rs`), and that matches.

**Honest results.** A check that ran partly, on a stale file, or didn't finish is never reported
as clean. fp's support labels (observed / strong / moderate / weak, from the outcome table) say
how far to trust a finding. fp has no label yet for how far to trust a *clean* result. An
example is a file fp couldn't parse, or a language whose finding was never calibrated.

**Dispositions.** The agent can mark a finding:

- `false-positive`: tied to that line's content, so it lapses when the line changes.
- `suppress`: an inline comment, visible in git.
- `defer`: lasts for the session only.
- `flagged`: kept until the fix is observed.

There is deliberately no "fixed" mark. A fix is observed when a fresh scan no longer finds it,
never asserted, so an agent can't report a fix that didn't land. The reasons are logged "for
rule-tuning telemetry".

For fp, these marks are a second source of labels next to `fixed_later`. They are cheap and
immediate, but biased: an agent dismisses a finding to get on with its task. They can't replace
outcome labels. Two uses are clear, though:

- A rule that agents dismiss far more often than its outcome rate predicts is noise to agents,
  even when it is right. That is worth knowing for how fp words the finding.
- A fix that is observed, never asserted, is the rule fp already follows with `fixed_later`.

**Not blocking.** fp-4nl's decision stands: fp's output is advice, never a gate. pi-lens blocks
on errors: type errors, unused bindings, and the highest-severity findings of its security
scanners. Those are wrong whatever happens later. fp's findings are risks, not errors. Even the
best of them only doubles the chance of a later fix (note 23), so blocking on them would stop
far more good changes than bad ones. What fp can take is the *two-tier shape*, with its tiers
renamed:

1. **Act on this:** findings with strong support that this change introduced.
2. **For reference:** counts of the rest, with the command that lists them.

## Triggered guidance: defect shapes

`docs/defect-shapes.md` is pi-lens's own catalogue of the mistakes its agents keep making. It
holds 98 numbered shapes in 7 blocks, and each block is guarded by a trigger line:

```
<!-- trigger: {"paths": ["clients/path-*.ts", ...], "diff": "PathKeyedMap|path\\.resolve\\(|..."} -->
```

A block applies to a change when one of the changed files matches `paths`, or one of the added
lines matches `diff`. One block, `{"always": true}`, applies to every change. Scripts read the
triggers to pick the blocks for an agent's brief (`scripts/lib/brief-catalog.mjs`) and to check
pull request bodies (`scripts/check-pr-body.mjs`). The agent reads only the shapes that bite the
code it is touching.

14 shapes also name a *census*. A census is one command that lists the shape's open members. A
pull request that fixes members quotes the census before and after, so progress is counted, not
claimed. The file has had 64 commits since 2026-10-26, so it is maintained, not written once.

This is fp-k19's "read these first while working", written by hand and keyed on paths and diffs
instead of on measured reading. It fits fp in three ways:

- **It is project rules, so it goes in config.** Each project writes its shapes. Following
  fp's rule against project rules in code, fp would read blocks from the project's `fp.toml`
  or a file it names. Each block has its `paths` and `diff` triggers and its text, and fp
  hard-codes none.
- **fp can deliver it at the moments it already has:**
  - `fp plan FILE...`, from the files the agent names;
  - `fp review` and the pre-commit hint, from the change's paths and added lines;
  - the task-pickup hint (fp-4nl.4).
- **fp can measure it, which pi-lens can't.** A trigger is a predicate on a change, like any
  fp finding. So `fp calibrate` can ask whether changes that fire a block are fixed later more
  often than others of their size. If they are, the block is earning its place. If they are
  not, either the shape is already handled, or the trigger is too wide. A census over time
  shows whether a shape is shrinking.

That last point is what fp adds. pi-lens has 98 shapes from experience and no way to tell
which still matter. fp would give each one the same outcome test its own findings get.

## What to do

1. **Test pi-lens's and CodeRabbit's rules** against later fixes and review outcomes on the
   eleven projects (fp-2bz.14, sent to fpdev1). Rules that hold become candidate findings.
   Rules that don't stay as they are: lint for style, with no claim about defects.
2. **Shape fp's advice as two tiers,** "act on this" and "for reference", with counts and a
   drill-down command for the second tier. Also label a clean result fp can't vouch for. To be
   filed under fp-4nl.
3. **Triggered guidance from config.** Blocks with `paths` and `diff` triggers, delivered by
   `fp plan`, `fp review` and the pickup hint, and calibrated like findings. To be filed under
   fp-k19. pi-lens's own `defect-shapes.md` is a ready test case: 98 shapes over 20,000
   commits of history.
4. **Dispositions as data:** later, and only if fp gets an interactive surface (an MCP tool or
   a hook) where an agent can answer back. Until then, review replies (`author_replies` in the
   join) are the nearest thing.
5. **pi-lens as a twelfth project.** Its pull requests and reviews are being collected
   (`pi-lens-text`). Then it gets the same dump, join and pool as the other eleven. It is the
   one project in the set whose authors run an edit-time checker, which makes it a useful
   contrast.
