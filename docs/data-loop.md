# The data loop

Design for fp-xej. Status: design only; nothing here is built yet. The beads that build it are
fp-xej.2 (IN), fp-xej.3 (OUT) and fp-xej.4 (fp reads the summary).

## Problem

`footprint.db` (see [events.md](events.md)) lives on home1 and records only sessions run there.
Agents in wicket boxes do most of the work and are neither recorded nor shown what the database
holds, so `fp plan` and `fp` in a box fall back to history and structure alone. The loop:

```
 box's pi session  --IN-->  footprint.db on home1  --OUT-->  mf package  -->  fp in a box
   (run dirs)             (nightly: fp mine sessions)      (nightly summary)       |
        ^                                                                           |
        +------------------------------- MEASURE <---------------------------------+
```

Nothing is committed to a repository and no CI runs: both jobs are systemd timers on home1 and the
output is a package on the forge.

## 1. The session source

pi writes each session as `<time>_<session id>.jsonl` under `state/pi/sessions/<cwd>/` of the run.
`fp mine sessions --harness pi` reads exactly this (src/mine/pi.rs). Measured by the operator on
home1 (2026-12-22):

* **wicket's run archive does not hold it.** The archive is wicket's sealed, encrypted store
  (`/var/lib/wicket/store/sealed/r/archive/`, no `wicket archive` command). Per run it keeps
  `transcript.jsonl` (the ACP transcript), `acp-client.jsonl`, the logs and `manifest.json`.
  wicket's `docs/reference/files.md`: workspaces, `/tmp` and state are never archived, and pi's
  JSONL is under state.
* **The ACP transcript is not enough.** Its `tool_call`/`tool_call_update` have title, kind,
  status, `rawInput`, `rawOutput`, but locations are nearly always missing, and `usage_update`
  carries only `used` and `size`: no token counts and no model per call. Reads' paths would have
  to be guessed from `rawInput` per tool, with no per-call tokens or cost. A reader for it would
  be a second parser that gives less.
* **pi's JSONL is on home1 while the run's files exist**: `/var/lib/wicket/runs/<run>/state/pi/sessions/<cwd>/<time>_<session id>.jsonl`
  (version 3; types `session`, `model_change`, `thinking_level_change`, `session_info`,
  `message`, `custom_message`, `custom`, `compaction`; one example is 1.7 MB with 254 assistant
  messages carrying usage and 387 tool results). Run files are **kept 3 days after a run ends,
  or less when the node passes its size budget, which has happened.** A nightly job therefore
  sees every run, unless the budget evicts one first.
* **Wakes keep the session id and file name** in each run's state: one session appeared under 27
  runs. 13 copies of one session were byte-identical (failed wakes, wk-lpwpd). A copy that grows
  after a real wake has not been observed yet; section 2 handles it without assuming it.
* **Other nodes.** Boxes on wicket-n2 and ovh keep their run files on their own node, not on
  home1. `sudo wicket agents files` restores a hibernated agent's saved state on home1, which
  covers agents that are asleep, not finished runs on those nodes.

### Options

| | A: home1 reads run directories | B: wicket archives pi's session files | C: fp in the box writes its own records |
|---|---|---|---|
| covers home1 boxes | yes, 3 days | yes, for ever (archive retention unset) | yes |
| covers wicket-n2, ovh | no, unless a nightly job runs there too | yes | yes |
| what is mined | the whole JSONL, by the tested miner | the same | names and counts the box chose |
| privacy | raw JSONL is read on home1 (as root, or user `wicket`); the DB keeps names and counts | raw JSONL sits in the archive: more kept than needed | nothing but names and counts leaves the box |
| needs from others | a user able to read `/var/lib/wicket/runs` | wicket adds a generic archive path (a path the image names; wicket takes nothing specific to pi) | fp hooks pi (no hook API for pi is known) or a session-end step, and a run output wicket collects |
| loses | runs evicted before the job (size budget), other nodes | nothing | a session that ends abnormally writes nothing |
| build cost | none beyond fp-xej.2 | a wicket bead | a recorder in fp and a delivery path, and a second reader of pi's format |

**Decision: A now.** It needs nothing from anyone, uses the miner that exists and tests, and the
3-day window is ample for a nightly job. Two measurable gaps, and each has its remedy:

1. Evicted runs (size budget): the job prints, each night, the number of runs it saw and the
   number of sessions mined, and the run directories' ages; the operator looks at it after a week.
   If sessions go missing, or other nodes matter, ask wicket for **B** (a generic archive path
   named by the image, here `state/pi/sessions`): the mining job doesn't change except for its
   input directory.
2. Other nodes: run the same job on wicket-n2 and ovh against their own run directories and
   ship the **mined records** (`fp mine sessions` JSONL, names and counts only; it has no text)
   to home1's `fp db import --source box`, not the raw JSONL. Out of scope for fp-xej.2 and
   decided by the operator (it needs a timer and a path on each node).

**C is not chosen**: it is the most private, but it duplicates the miner, relies on a session-end
event pi may not give, and loses crashed sessions, which are the interesting ones. It stays the
fallback if the operator won't let a job read raw run directories.

### Commands on home1

`RUNS=/var/lib/wicket/runs`. The job runs as root or as user `wicket`.

```sh
# what is there: runs with pi sessions, oldest and newest
ls -d "$RUNS"/*/state/pi/sessions 2>/dev/null | wc -l
ls -ld --time-style=+%F "$RUNS"/*/state/pi/sessions | awk '{print $6}' | sort | sed -n '1p;$p'
# a woken agent: one session id, several runs; does a later copy extend an earlier one?
find "$RUNS" -name '*_SESSIONID.jsonl' -printf '%T+ %s %p\n' | sort
# for two copies A (older) and B (later):
wc -l A B; head -n "$(wc -l < A)" B | cmp - A && echo "B extends A (or equals it)"
# forks: sessions with a parent
jq -c 'select(.type=="session" and .parentSession)|{id,parentSession}' "$RUNS"/*/state/pi/sessions/*/*.jsonl | wc -l
# ACP transcripts, for reference only
wicket logs RUN --stream transcript | head
```

The first command that finds a growing copy settles the open point of section 2 and goes in a
note to this document (fp-xej.2 includes a test for it either way).

## 2. Session identity

An agent sleeps and wakes across runs; pi appends to one file while a session lives, and a later
run of the same agent has the same file name in its state, possibly longer (one session was seen
under 27 runs; 13 copies were byte-identical). Each session must be counted once, and no copy is
assumed to hold the others.

* **Key**: `(source, session)` where `source` is `box` and `session` is pi's session file stem
  (`<ts>_<uuid>`: what `mine_mapped` already uses), which is unique across machines. Not the run
  id: one session spans runs, and one run can hold several sessions.
* **Ledger**: a table `mined(source, session, first_run, lines, bytes, prefix_sha256, mined_at)` in
  `footprint.db`, written in the same transaction as the events. `lines` is the number of JSONL
  lines mined and `prefix_sha256` the hash of those lines.
* **Mining a copy** with `n` lines whose first `lines` lines hash to `prefix_sha256`:
  * not in the ledger: mine it;
  * `n > lines` and the first `lines` lines hash to `prefix_sha256` (an extension, the usual
    case): replace the session's rows (`db::replace_sessions` already deletes and inserts in one
    transaction) and update the ledger;
  * `n == lines` and the hash is equal (a copy of what was mined, the common case of a failed
    wake): skip, change nothing (`unchanged`);
  * `n < lines` (an older copy, a run directory from before the last wake): skip (`older`). Only
    the hash of all `lines` lines is kept, so a shorter copy is not checked against it; it can't
    change what is stored;
  * `n >= lines` and the first `lines` lines don't hash to `prefix_sha256` (same id, different
    content): keep what is mined, count a `conflict` in the job's summary line, log the file's
    name on stderr, and make the job exit 3. Never merge.
  Within one night's run the copies of a session are grouped by id and tried largest file first, each
  by the rules above against what the ledger holds, so the order the directories are listed in
  never matters, and the identical copies cost one hash each.
  A partly written last line (a session still running when archived) is ignored: only complete
  lines count, so the next, longer copy extends it.
* **Forks**: pi's `/fork` and `/tree` write a new file (new id, `parentSession` set) that starts
  with a copy of the parent's entries. Counted naively, the prefix is counted twice. The rule
  (an entry belongs to the first file, by header timestamp, that holds its entry `id`; a fork's
  mining skips entries the parent holds) is **not built in fp-xej.2**: no fork has been
  observed yet, and the counts are only inflated by a fork's shared prefix. The `jq` line in
  section 1 counts them; if forks are common a bead builds the rule (an `already` set of entry
  ids in `pi::mine_mapped`) with a fork fixture.
* Idempotence follows: running the nightly job twice, or over every run directory each night,
  changes nothing the second time (`stored 0, unchanged N`).

## 3. Privacy: names and counts only

The box's JSONL holds prompts, file contents and command output. Mining already drops text
(events.md, "What is never stored"). The loop adds two rules, enforced in code and by a test that
lists the columns:

* Rows from `source = 'box'` are written with `pattern` NULL (a search's query is free text the
  agent wrote, the one free-text field mining keeps) and `error` limited to the fixed kinds
  (`not unique`, … `other`), which is already so.
* The summary (section 4) is built only from the columns below, and holds counts and repository
  paths, no text.

`events` columns kept for `source = 'box'`:

| column | kept | why |
|---|---|---|
| `source`, `session`, `kind`, `task`, `id` | yes | identity and order |
| `at` | yes | the period; the summary keeps dates, not times |
| `path`, `start_line`, `end_line` | yes | file names and line numbers, relative to the repository |
| `bytes` | yes | a count |
| `via` | yes | the tool or program that read or edited (`Read`, `sed`, …) |
| `program` | yes | the bare program name of a `run`/`check` |
| `passed`, `failed` | yes | flags |
| `input`, `cache_read`, `cache_write`, `output`, `cost`, `cost_from_provider` | yes | counts of tokens and USD |
| `model`, `harness`, `version`, `agent` | yes | names |
| `repo`, `branch`, `commit_sha`, `dirty` | yes | repository root as mapped on home1, branch name, commit |
| `changed`, `lines` | yes | file names and changed-line numbers of a task end |
| `error` | yes | one of the fixed kinds, never text |
| `pattern` | **no** (NULL) | the agent's query: free text |

Not read at all: prompts, assistant text, tool results' content, command lines past the program
name, environment. The summary additionally leaves out paths that don't exist at the repository's
HEAD (a deleted file, or a path that was a typo or a secret's name) and carries no session
ids, models, branches or timestamps finer than a day. The repository root is replaced by its
name in the summary.

## 4. The summary format

One JSON file per repository: `activity.json`, UTF-8, keys sorted, one file per package.

```json
{
  "format": "fp-activity",
  "version": 1,
  "repo": "footprint",
  "from": "2026-09-23",
  "to": "2026-12-22",
  "generated": "2026-12-23",
  "head": "d82fda6…",
  "sessions": 412, "tasks": 3120,
  "truncated": false,
  "files": [
    {"path": "src/db.rs", "reads": 812, "read_bytes": 9120331, "edits": 64,
     "edited_in": 51, "failed_edits": 9, "failed_checks": 14, "tasks": 203}
  ]
}
```

* `reads`, `read_bytes`, `edited_in` (tasks that changed it), `tasks` (tasks that read or changed
  it) are `FileActivity` (`db::repo_activity`), unchanged. `edits` counts successful edit
  records; `failed_edits` the failed ones; `failed_checks` counts failed `check` records
  (test/build/lint) in tasks that changed the file: checks aren't about a file, so this is
  "failed checks while working on it".
* **Period**: the 90 days ending at `to` (UTC date, the day before generation), by task start
  time. A rolling window keeps the numbers about how agents work now. `from`/`to`/`generated`
  are dates; fp prints the age from `generated`.
* **Version**: `version` is an integer. Fields are added within a version, never changed or
  removed (as `--json` elsewhere); a reader ignores unknown fields and refuses a larger
  `version` with a one-line note and carries on without data.
* **Size bound**: at most 500 files, the most `tasks` first (ties by path), and at most 128 KiB
  of JSON; past either, the least-touched files are dropped and `truncated` is true. A file not
  listed is not "never touched". A repository with no activity in the period gets no package.
* What the summary can't carry: per-task line focus (`unfocused_reads`) and per-session records.
  fp with only the summary shows the per-file lines and omits those findings, saying so.

## 5. Delivery: fp fetches the mf package

Options:

| | freshness | box side | cost |
|---|---|---|---|
| **fp fetches the package** | nightly | `fp` runs `mf package download`, caches the file, falls back to nothing | a reach rule for the package path in each zone |
| in the image | image build age (weeks) | none | an image rebuild per night, and every image carries every repo's data |
| a clone step | nightly | a script in the repo or the box's setup | an extra step per box start; the data is not in the repository (nothing is committed) |

Decision: **fp fetches**. It is the only one fresh to the day without rebuilding images, it
keeps the data out of git, and `mf` is already in the image. The package is `fp-activity-REPO`
(one per repository, so a box fetches only its own), version `YYYY-MM-DD` (the generation date),
files `activity.json` and `activity.manifest.json`, uploaded plain, **not** through `scripts/datasets/pin`:
the box image has `tar` but no `zstd`, and the file is at most 128 KiB, so compression buys nothing.
The manifest is `{"package","version","repo","format","bytes","sha256"}`, `bytes` and `sha256`
being `activity.json`'s. (`pin`'s `PACKAGE.tar.zst` layout is for the research datasets.)

In a box, when there is no local DB (`~/.local/share/footprint/footprint.db`) fp:

1. reads `$XDG_CACHE_HOME/footprint/activity-REPO.json` when it is under 24 hours old;
2. else, with `mf` on the PATH and the repository's name known (the `origin` remote's last
   path segment), lists the versions with `mf --json package list fp-activity-R` (a JSON array, newest first, each
   with `version`, `pinned`, `created` and `files[]` of `name`, `size`, `sha256`: checked against
   `mf --json package list fp-main` on 2026-12-22), takes the newest and
   downloads, as `scripts/datasets/get` does, with a 5 s timeout each:
   `mf package download fp-activity-R VERSION activity.manifest.json -o DIR/activity.manifest.json` and
   `mf package download fp-activity-R VERSION activity.json -o DIR/activity.json` (mf checks the
   download against its sha256); it also checks `bytes` and `sha256` against the manifest and
   writes the cache;
3. on any failure (no mf, no token or forge, a 403 because the zone has no reach, no package, a bad hash, a manifest `format`/`version` it doesn't know, a bigger
   `version`) it does as it does today and says nothing more than one line on stderr in
   `--verbose`.

fp says the age: `agents: from the activity summary of 2026-12-22 (1 day old, 90 days to
2026-12-21)`; over 7 days old it says it is stale and doesn't rank by it. With a local DB the DB
wins and the summary is not read. `--no-agents` leaves it out as it does the DB. Output with no
summary is byte for byte what it is today.

### Decided: one package per repository, in that repository's own store

The operator chose (a). `fp-activity-R` is published to `R`'s package store. No new permission is
needed: the wicket, microforge and footprint dev zones already reach `/api/repos/R/**` with
`/api/repos/R/packages/**` injected (the entries are `GET /api/repos/R/packages/**` in reach and
the matching `Authorization` injection; the operator confirms with `box check` from each zone). A project whose zone lacks them gets no summary and fp
carries on (step 3 above); fp never asks for access itself. fp-xej.4 checks the fetch from one box
each of wicket, microforge and footprint.

Publishing needs an owner token for `R`, so it runs on home1, not in a box.

**Retention.** Versions are published unpinned (never `mf package pin`; this is why `fp-loop-out`
calls `mf package upload` and not `scripts/datasets/pin`, which pins). Unpinned versions expire
on mf's own schedule. Each version is at most 128 KiB (section 4) plus a manifest, so a year of
nightly versions is under 50 MB per repository; the plan is:

1. fp-xej.3 reads mf's expiry for unpinned versions (`mf package list fp-activity-R` shows what is
   kept) and states it here.
2. After publishing, `fp-loop-out` deletes versions older than 14 days with `mf package delete` (refused only for pinned
   versions; it also clears an upload cut short); if that proves unusable, fp-xej.3 asks mf for per-package keep-last-N (N = 14) and until
   then relies on the expiry. Nothing here depends on old versions: fp reads only the newest.
3. If expiry were longer than 30 days and mf had neither, the job publishes under a fixed
   version name that is overwritten, if mf allows it; otherwise the bead reports back rather than
   piling up on the object store.

**Install on home1** (the operator does it, as root, from a footprint checkout at the merged commit):

```sh
# IN (fp-xej.2): the script, its units, the repositories file and the database directory
getent group fp-loop >/dev/null || groupadd --system fp-loop
install -m 0755 scripts/loop/fp-loop-in /usr/local/bin/
install -m 0644 scripts/loop/fp-loop-in.service scripts/loop/fp-loop-in.timer \
                'scripts/loop/fp-loop-fail@.service' /etc/systemd/system/
install -d -m 0755 /etc/fp-loop && $EDITOR /etc/fp-loop/repos          # NAME REPO PATH per line
install -d -m 2775 -o root -g fp-loop /var/lib/fp-loop                    # the DB: setgid, group fp-loop
fp --version                                                           # fp-main from mf, on root's PATH
systemctl daemon-reload && systemctl enable --now fp-loop-in.timer
systemctl start fp-loop-in.service && journalctl -u fp-loop-in -n 5     # first run now
systemctl list-timers 'fp-loop-*'
# OUT (fp-xej.3) adds, with its own files:
#   useradd --system -g fp-loop fp-loop
#   install -m 0600 -o fp-loop /path/to/owner-token /etc/fp-loop/token   # MF_TOKEN_FILE, read by OUT only
#   fp-loop-out, fp-loop-out.service, fp-loop-out.timer
```

Section 7 shows the two scripts; fp-xej.3 ships them with the systemd units (`OnCalendar=02:10`
and `03:00`, `Persistent=true`, `User=root` for IN, which reads run directories, and the token only
in OUT's `EnvironmentFile`).

## 6. Measurement plan

Question: does giving agents the summary change what they do?

* **Arms**: per agent (so per session: a session spans many runs and wakes), fixed at the
  agent's first run: arm = hash of that first run's id. Arm A reads the summary; arm B has
  `FP_ACTIVITY=off` in its environment (fp then acts as without a package), set by whoever
  spawns the agent and kept across its wakes. Roughly half each, for a repository that has the
  package. The variable isn't in the transcript, so the analysis recomputes the arm from the
  ledger's `first_run`, written when the session is first mined and **never changed when a
  longer copy replaces the rows**. A session whose runs disagree about the variable (a wake that
  lost the environment) is excluded and counted; fp-xej.2 checks what a wake keeps.
* **Unit**: a task that edited at least one file in the repository (`editing_tasks`, db.rs).
* **Primary outcome**: bytes read per file edited in the task (`read_bytes / files_edited`),
  because the summary says which files are read a lot and edited rarely. **Secondary**: reread
  bytes, failed edits, failed checks per task, turns and tokens per task (`task_activity`), and
  rework: a task's change fixed later (`fp mine waste`) and merge outcomes (`fp mine outcomes`).
* **Exposure check**: an arm-A task counts as exposed only if its session has a `run` of
  `fp` (the program name is recorded). Report intention-to-treat first, exposed-only second.
* **Analysis**: per-repository difference in the median primary outcome with a bootstrap 95%
  interval resampling sessions (tasks in one session aren't independent), then pooled by
  repository. Also a before/after comparison on the same repositories from the pre-loop weeks, as a
  sanity check only (agents and tasks change over time).
* **Stopping**: after 200 editing tasks per arm or 6 weeks. Report the interval whatever it is;
  a null is an acceptable answer and means the summary can stay or go on cost alone.
* **Confounds named in advance**: the summary is built from arm B's sessions too (they are mined
  like any), so it is not "learning" from arm A only; beads differ in difficulty, so assign by run
  and compare within the repository and model (`model` is recorded).
* Report as a research note, with the numbers in a pinned package as the other results are
  (docs/datasets.md).

## 7. The nightly jobs on home1

Two jobs, so a failed publish never loses mined sessions, both systemd timers (`Persistent=true`):

* **IN** runs as **root** (it reads `/var/lib/wicket/runs`) and writes the database.
* **OUT** runs as the forge user **`fp-loop`** (the operator names it), with
  `EnvironmentFile=/etc/fp-loop/env` holding `MF_TOKEN_FILE=/etc/fp-loop/token` (readable by
  that user only, owner rights on every repository listed). It only reads the database.
* The database is an explicit path in both, not `$HOME`: `DB=/var/lib/fp-loop/footprint.db` (IN
  passes `--db "$DB"`; OUT too). The database is in WAL mode, so a reader needs to create `-shm`/`-wal` beside it: the directory
  is `2775 root:fp-loop` (setgid, so new files take the group), IN's service has `Umask=0002`, and
  the files are `0664 root:fp-loop`. OUT opens it read-only through `db::open_read`, writing only
  those two side files.
* A failed run is noticed with `systemctl --failed` and `OnFailure=` on each service, which
  starts `fp-loop-fail@%n.service` (the operator's mail or message command); the timer's
  `Persistent=true` catches up after a reboot, and section 7's same-day rule makes a catch-up
  plus the schedule harmless.

Repositories to summarise are listed in `/etc/fp-loop/repos` as `NAME REPO PATH`, one per line
(`footprint footprint /srv/git/work/footprint`; REPO is the forge repository, which may differ
from NAME). PATH must be a clone on home1 with an `origin` on the forge (it is the `--repo` for
the export, and the box's checkout path `/workspace/NAME` is mapped onto it).

IN, 02:10 (`fp-loop-in.timer`, `OnCalendar=*-*-* 02:10`; on each node that runs boxes, section 1):

```sh
# /usr/local/bin/fp-loop-in
set -eu
DB=/var/lib/fp-loop/footprint.db
RUNS=/var/lib/wicket/runs
maps=$(while read -r name _ path; do printf -- '--map-path /workspace/%s=%s ' "$name" "$path"; done < /etc/fp-loop/repos)
fp mine sessions --harness pi --into-db --db "$DB" --source box $maps "$RUNS"/*/state/pi/sessions
```

This is `scripts/loop/fp-loop-in` (fp-xej.2), which also reads the maps from
`/etc/fp-loop/repos`, takes `FP_LOOP_RUNS`, `FP_LOOP_DB` and `FP_LOOP_REPOS` from the environment
for a test, treats no run directories as fine and drops to `umask 0002` for the database. `--source box` turns the ledger
on (section 2) and drops search patterns (section 3); `--remine` mines every copy again, for a
new fp that reads more. Run files last 3 days, so the job mines every run directory each night:
idempotent, and bounded by what the node keeps. It prints `fp: stored N, unchanged M, older K,
conflicts C, busy B` (busy: a file that changed while it was read, left for the next night); the
unit fails on a non-zero exit, and on exit 3 for a conflict. `--since DAYS` by file mtime is for if
the directory ever gets big.

OUT, 03:00 (`fp-loop-out.timer`, `OnCalendar=*-*-* 03:00`; `fp activity export` is fp-xej.3's command):

```sh
# /usr/local/bin/fp-loop-out
set -u
DB=/var/lib/fp-loop/footprint.db
day=$(date -u +%F)
out=$(mktemp -d)
bad=0
while read -r name repo path; do
  fp activity export --repo "$path" --name "$name" --db "$DB" --days 90 -o "$out/$name" || { bad=1; continue; }
  [ -s "$out/$name/activity.json" ] || continue      # no activity in the period: no package
  # the store is the repository's own (option a): -R, not whatever the clone's origin says
  mf --json -R "$repo" package list "fp-activity-$name" 2>/dev/null \
     | jq -e --arg v "$day" 'any(.[]; .version == $v)' >/dev/null && continue   # rerun the same day
  mf -R "$repo" package upload "fp-activity-$name" "$day" \
     "$out/$name/activity.json" "$out/$name/activity.manifest.json" || bad=1
done < /etc/fp-loop/repos
rm -rf "$out"
exit $bad
```

Versions are left unpinned so they expire (section 5, retention). `fp activity export` writes the
manifest beside `activity.json`. `-R "$repo"` puts each package in its own repository's store; the
token (`MF_TOKEN_FILE`) needs owner rights on every repository listed, and the operator confirms
that when installing. **A second run on one day** (a retry, a manual run, a catch-up) finds the version
with `mf --json package list` and skips the upload (files never change once uploaded): harmless, and
the first run of the day wins. A failed export or upload sets the exit status to 1 after the
other repositories were tried; the unit fails (see above). The previous night's package is still the newest,
and fp says how old it is.
