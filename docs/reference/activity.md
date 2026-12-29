# Agent activity summaries

`fp activity export` writes a per-repository summary from a local activity database. Its
options are in the [research commands](research-commands.md). A summary lets fp use aggregate
agent activity when the reader has no local database. It contains counts and repository paths,
not transcript text, command arguments, search patterns, session IDs or model names. Only paths
that exist in the repository's current tree are included; review a summary before publishing it.

## Format

The export writes UTF-8 `activity.json` and `activity.manifest.json`. The summary's `format` is
`fp-activity`, and its integer `version` is 1. Fields may be added within a version; readers
ignore unknown fields and do not use a newer version. The summary records `repo`, `head`,
`from`, `to`, `generated`, `sessions`, `tasks`, `truncated` and `files`. Dates are UTC dates;
the window contains tasks begun from `from` through `to`. By default it covers 90 days ending
the day before generation.

Each file has a `path`, `reads`, `read_bytes`, `edits` (successful edits), `failed_edits`,
`edited_in` (tasks that changed it), `tasks` (tasks that read or changed it), and
`failed_checks` (failed checks in tasks that changed it, not necessarily checks of that file).
At most 500 files and 128 KiB of JSON are retained, most tasks first with ties ordered by path;
`truncated` says files were dropped. An absent file is not necessarily untouched. Per-task line
focus and per-session records are not in the summary.

The manifest identifies `package`, `version`, `repo` and `format`, with the `bytes` and
`sha256` of `activity.json`. An export with no activity in the period does not produce a
summary.

## Publishing and reading

Publish the two files, uncompressed, as a package named `fp-activity-NAME` in that repository's
forge package store, where NAME is the repository name. The exported manifest uses its generation
date as the package version. fp lists versions and downloads the newest package's manifest and
summary using `mf`, verifying the manifest's format, byte count and SHA-256 before caching it.
The package store's access controls determine who can read the summary.

A local activity database takes precedence. Otherwise fp looks for a summary only when `MF_URL`
is set and the checkout's `origin` names a repository on that forge. `--no-agents` or
`FP_ACTIVITY=off` disables it. `FP_MF` can name another `mf` executable. The cache is under
`$XDG_CACHE_HOME/footprint` (or `~/.cache/footprint`); a cached download is reused for 24 hours.
A failed fetch is remembered for 10 minutes, and the fetch has a five-second budget. Failure
leaves fp without a summary; an origin on a different forge is reported on stderr. A summary
more than seven days old, dated in the future, or with a newer format version is not used.
When one is used, fp reports its dates and age. See [events](events.md) for local records and
[commands](commands.md#what-fp-reads-writes-and-connects-to) for access and network details.
