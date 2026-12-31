#!/usr/bin/env python3
"""The freeze of research note 51, checked, and the blinded run it allows (see HANDOFF.md).

    python3 -I -B scripts/copy-exposures/freeze.py check FREEZE
    python3 -I -B scripts/copy-exposures/freeze.py verify FREEZE REPOS [--archives DIR]
    python3 -I -B scripts/copy-exposures/freeze.py run FREEZE REPOS WORKDIR [--archives DIR]

`check` reads the manifest alone. `verify` also holds this checkout, each project's clone
(REPOS is a JSON object, project id to path) and the archives against it. `run` verifies, then
makes the blinded inputs of every project in the new directory WORKDIR: dump and its
exposure-only view, exposures, history and matches. It builds afresh under WORKDIR. It reads no
outcome of a change under study and runs no follower; the history and matches say which commits
before a change were fixes.
"""
import argparse
import calendar
import hashlib
import importlib.util
import json
import os
import pathlib
import re
import subprocess
import sys
import time

HERE = pathlib.Path(__file__).resolve().parent


def _module(name):
    # Loaded by its path: -I leaves this script's directory off the import path.
    spec = importlib.util.spec_from_file_location(name, HERE / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


blind = _module("blind")

SCHEMA = "fp-copy-freeze/1"
DAY = 86400
PERIOD_DAYS, HORIZON_DAYS = 365, 60
SEEDS = {"matching": 20261231, "bootstrap": 20261231, "readings": 20270101}
REVISIONS = ("build", "extractor", "follower", "history", "matcher")
COMMANDS = {
    "dump": "fp calibrate --root {repo} --dry-run --window 60 --max-changes {max_changes} "
            "--dump {out}",
    "extract": "extract.py {repo} {head} {out} --since {since} --until {until}",
    "history": "history.py {repo} {exposures} {out}",
    "match": "match.py {manifest} {out} --seed 20261231",
    # Step 5, once outcomes are opened: recorded here, never run by this script.
    # OBSERVED is the snapshot in Unix seconds.
    "follow": "follow.py {repo} {head} {observed} {requests} {out}",
}
ID = blind.ID
SHA256 = re.compile(r"[0-9a-f]{64}\Z")
NAME = re.compile(r"[A-Za-z0-9_][A-Za-z0-9._-]*\Z")


class Invalid(ValueError):
    pass


def need(ok, what):
    if not ok:
        raise Invalid(what)


def keys(obj, names, what):
    need(isinstance(obj, dict), f"{what}: not an object")
    need(set(obj) == set(names),
         f"{what}: missing {sorted(set(names) - set(obj))}, unknown {sorted(set(obj) - set(names))}")


def a_string(v, what, pattern=None):
    need(isinstance(v, str) and v and "<" not in v, f"{what}: not filled in")
    need(pattern is None or pattern.match(v), f"{what}: malformed")
    return v


def utc(v, what):
    a_string(v, what)
    try:
        return calendar.timegm(time.strptime(v, "%Y-%m-%dT%H:%M:%SZ"))
    except ValueError:
        raise Invalid(f"{what}: not YYYY-MM-DDTHH:MM:SSZ") from None


def slug(project_id):
    return project_id.replace("/", "__")


def check(freeze):
    """Raise `Invalid` unless the manifest is whole and agrees with note 51."""
    keys(freeze, ("schema", "revisions", "fp_version", "seeds", "commands", "archives",
                  "projects"), "freeze")
    need(freeze["schema"] == SCHEMA, "freeze: not " + SCHEMA)
    keys(freeze["revisions"], REVISIONS, "revisions")
    for name in REVISIONS:
        a_string(freeze["revisions"][name], f"revisions.{name}", ID)
    need(len(set(freeze["revisions"].values())) == 1,
         "revisions: all five are built from one checkout, so they are one commit")
    a_string(freeze["fp_version"], "fp_version")
    need(freeze["seeds"] == SEEDS, f"seeds: note 51 fixes {SEEDS}")
    need(freeze["commands"] == COMMANDS, "commands: not the ones this revision runs")
    need(isinstance(freeze["archives"], list), "archives: not a list")
    files = set()
    for n, a in enumerate(freeze["archives"]):
        what = f"archives[{n}]"
        keys(a, ("package", "version", "file", "sha256"), what)
        for key in ("package", "version", "file"):
            a_string(a[key], f"{what}.{key}", NAME)
        a_string(a["sha256"], f"{what}.sha256", SHA256)
        need(a["file"] not in files, f"{what}: a file twice")
        files.add(a["file"])
    need(isinstance(freeze["projects"], list) and freeze["projects"], "projects: none")
    slugs = set()
    for n, p in enumerate(freeze["projects"]):
        what = f"projects[{n}]"
        keys(p, ("id", "remote", "default_branch", "head", "pin", "snapshot", "since", "until",
                 "max_changes"), what)
        a_string(p["id"], f"{what}.id")
        need(all(NAME.match(part) for part in p["id"].split("/")), f"{what}.id: malformed")
        need(slug(p["id"]).lower() not in slugs, f"{what}: a project twice")
        slugs.add(slug(p["id"]).lower())
        a_string(p["remote"], f"{what}.remote")
        need(re.search(r"[/:]" + re.escape(p["id"]) + r"(\.git)?/?\Z", p["remote"]),
             f"{what}.remote: does not end in the project id")
        a_string(p["default_branch"], f"{what}.default_branch")
        a_string(p["head"], f"{what}.head", ID)
        need(p["pin"] == f"{p['head']}\trefs/heads/{p['default_branch']}",
             f"{what}.pin: not the line `git ls-remote` gives for this head and branch")
        t = utc(p["snapshot"], f"{what}.snapshot")
        need(p["since"] == t - (PERIOD_DAYS + HORIZON_DAYS) * DAY
             and p["until"] == t - HORIZON_DAYS * DAY,
             f"{what}: since and until must be {t - 425 * DAY} and {t - 60 * DAY}")
        need(type(p["max_changes"]) is int and p["max_changes"] > 0, f"{what}.max_changes")


def git(repo, *args):
    # Nothing in the environment may point git at another repository.
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    done = subprocess.run(["git", "--no-replace-objects", "-C", str(repo), *args],
                          capture_output=True, text=True, env=env)
    need(done.returncode == 0, f"git {args[0]} failed in {repo}")
    return done.stdout.strip()


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def fp_version(tool):
    found = re.search(r'^version = "([^"]+)"', (tool / "Cargo.toml").read_text(), re.M)
    need(found, "Cargo.toml: no version")
    return found[1]


def verify_tool(freeze, tool):
    need(git(tool, "rev-parse", "HEAD") == freeze["revisions"]["build"],
         "the checkout running this is not at the frozen revision")
    need(git(tool, "status", "--porcelain", "--untracked-files=all") == "",
         "the checkout running this has changes")
    need(fp_version(tool) == freeze["fp_version"], "fp_version differs from the checkout's")


def verify_project(p, repo):
    """The first-parent ids of the pinned head, and the counts behind `max_changes`."""
    what = p["id"]
    need(git(repo, "config", "--get", "remote.origin.url") == p["remote"],
         f"{what}: the clone's origin is not the project's remote")
    need(git(repo, "symbolic-ref", "--short", "HEAD") == p["default_branch"],
         f"{what}: the clone is not on the default branch")
    # `fp calibrate` measures whatever is checked out: it must be the pinned head.
    need(git(repo, "rev-parse", "HEAD") == p["head"], f"{what}: the clone is not at the pinned head")
    need(git(repo, "status", "--porcelain", "--untracked-files=all") == "",
         f"{what}: the clone has changes")
    need(git(repo, "rev-parse", "--is-shallow-repository") == "false", f"{what}: shallow clone")
    need(git(repo, "for-each-ref", "refs/replace") == "", f"{what}: the clone has replace refs")
    grafts = pathlib.Path(repo) / git(repo, "rev-parse", "--git-path", "info/grafts")
    need(not grafts.exists(), f"{what}: the clone has grafts")
    log = git(repo, "log", "--first-parent", "--format=%H %ct", p["head"], "--")
    chain = [(c, int(t)) for c, t in (line.split() for line in log.splitlines())]
    snapshot = utc(p["snapshot"], "snapshot")
    need(chain[0][1] <= snapshot, f"{what}: the head is later than the snapshot by commit time")
    since = snapshot - (PERIOD_DAYS + HORIZON_DAYS) * DAY
    # Newest first. The dump takes the newest N, so N reaches the oldest commit of the 425 days;
    # with commit times in order that is their number.
    at = [i for i, (_, t) in enumerate(chain) if t >= since]
    need(at, f"{what}: no commit in the 425 days before the snapshot")
    counts = {"in_425_days": len(at), "max_changes": at[-1] + 1}
    need(p["max_changes"] == counts["max_changes"],
         f"{what}: max_changes must be {counts['max_changes']} "
         f"({counts['in_425_days']} commits are dated in the 425 days)")
    return {c for c, _ in chain}, counts


def verify(freeze, repos, archives, tool):
    check(freeze)
    verify_tool(freeze, tool)
    need(isinstance(repos, dict) and all(isinstance(v, str) for v in repos.values()),
         "REPOS: not an object of project id to path")
    need(set(repos) == {p["id"] for p in freeze["projects"]},
         "REPOS: not exactly the frozen projects")
    need(not freeze["archives"] or archives is not None, "the freeze names archives: --archives")
    for a in freeze["archives"]:
        path = pathlib.Path(archives) / a["file"]
        need(path.is_file() and sha256(path) == a["sha256"],
             f"archive {a['file']}: missing, or not the frozen bytes")
    return {p["id"]: verify_project(p, repos[p["id"]]) for p in freeze["projects"]}


def build_env(target):
    """The environment of every child: nothing inherited may point git elsewhere or change what
    cargo builds, and `target` is where it builds."""
    env = {k: v for k, v in os.environ.items()
           if k == "CARGO_HOME" or not k.startswith(("GIT_", "CARGO", "RUSTC", "RUSTFLAGS"))}
    # Empty: no wrapper, also where cargo's configuration file names one.
    env.update(CARGO_TARGET_DIR=str(target), RUSTC_WRAPPER="", RUSTC_WORKSPACE_WRAPPER="")
    return env


def execute(argv, cwd, env, stdout=None, stderr=None):
    return subprocess.run(argv, cwd=cwd, stdout=stdout, stderr=stderr, env=env).returncode


def script(tool, name, *args):
    return [sys.executable, "-I", "-B", str(tool / "scripts" / "copy-exposures" / name), *args]


def run(manifest_path, repos, workdir, archives, tool, runner=execute):
    with open(manifest_path, "rb") as f:
        frozen = f.read()
    freeze = parse_json(frozen, manifest_path)
    workdir = pathlib.Path(workdir).resolve()
    histories = verify(freeze, repos, archives, tool)
    repos = {k: os.path.abspath(v) for k, v in repos.items()}
    for place in [tool, *repos.values()]:
        need(not workdir.is_relative_to(pathlib.Path(place).resolve()),
             "WORKDIR is inside a checkout")
    # A new directory: nothing left by an earlier run, at another head, can be picked up.
    need(not workdir.exists(), "WORKDIR exists already")
    workdir.mkdir(parents=True)
    (workdir / "restricted").mkdir(mode=0o700)
    # Cargo judges a build fresh by times: a target directory another checkout has used can hold
    # other source's binaries. This one is new.
    env = build_env(workdir / "build")

    def child(argv, stdout=None, stderr=None):
        return runner(argv, tool, env, stdout, stderr)

    manifest, receipt = [], {}
    for p in freeze["projects"]:
        repo, name = repos[p["id"]], slug(p["id"])
        chain, counts = histories[p["id"]]
        restricted, view = workdir / "restricted" / name, workdir / "view" / name
        restricted.mkdir(parents=True, mode=0o700)
        view.mkdir(parents=True)
        dump = restricted / "dump.jsonl"
        command = ["cargo", "run", "--release", "--locked", "--offline", "--quiet",
                   "--manifest-path", str(tool / "Cargo.toml"), "--bin", "fp", "--",
                   "calibrate", "--root", repo, "--dry-run", "--window", "60",
                   "--max-changes", str(p["max_changes"]), "--dump", str(dump)]
        # What it prints may report outcomes: saved, unread.
        with open(restricted / "dump.out", "wb") as out, open(restricted / "dump.err", "wb") as err:
            need(child(command, out, err) == 0,
                 f"{p['id']}: the dump failed; its output is in {restricted}, unread")
        blind.blind(dump, view / "dump-view.jsonl", chain)
        exposures, history = view / "exposures.jsonl", view / "history.jsonl"
        need(child(script(tool, "extract.py", repo, p["head"], str(exposures),
                          "--since", str(p["since"]), "--until", str(p["until"]))) == 0,
             f"{p['id']}: extract.py failed")
        with open(exposures, encoding="utf-8") as f:
            header = json.loads(f.readline())
        for key, wanted in (("head", p["head"]), ("since", p["since"]), ("until", p["until"]),
                            ("fp_version", freeze["fp_version"]), ("shallow", False)):
            need(header.get(key) == wanted, f"{p['id']}: the exposure file's {key} is not frozen")
        need(child(script(tool, "history.py", repo, str(exposures), str(history))) == 0,
             f"{p['id']}: history.py failed")
        manifest.append({"project": p["id"], "repo": repo, "exposures": str(exposures),
                         "history": str(history), "snapshot": utc(p["snapshot"], "snapshot"),
                         "head": p["head"], "since": p["since"], "until": p["until"]})
        receipt[p["id"]] = {
            **{k: p[k] for k in ("remote", "head", "snapshot", "since", "until")}, **counts,
            "sha256": {"dump": sha256(dump), "dump_view": sha256(view / "dump-view.jsonl"),
                       "exposures": sha256(exposures), "history": sha256(history)}}
    matches_manifest, matches = workdir / "view" / "match-manifest.jsonl", workdir / "view" / "matches.jsonl"
    matches_manifest.write_text("".join(json.dumps(m) + "\n" for m in manifest), encoding="utf-8")
    need(child(script(tool, "match.py", str(matches_manifest), str(matches), "--seed",
                      str(freeze["seeds"]["matching"]))) == 0, "match.py failed")
    release = workdir / "build" / "release"
    binaries = {name: sha256(release / name)
                for name in ("fp", "examples/copy-exposures", "examples/copy-history")}
    toolchain = {}
    for name in ("cargo", "rustc"):
        done = subprocess.run([name, "--version"], cwd=tool, env=env, capture_output=True,
                              text=True)
        toolchain[name] = done.stdout.strip()
    # Nothing may have moved while it ran.
    verify(freeze, repos, archives, tool)
    (workdir / "view" / "receipt.json").write_text(json.dumps(
        {"revision": freeze["revisions"]["build"], "projects": receipt,
         "freeze_sha256": hashlib.sha256(frozen).hexdigest(), "binaries_sha256": binaries,
         "toolchain": toolchain,
         "matches_sha256": sha256(matches)}, indent=1, sort_keys=True) + "\n", encoding="utf-8")


def parse_json(data, path):
    def once(pairs):
        need(len({k for k, _ in pairs}) == len(pairs), f"{path}: a key twice")
        return dict(pairs)
    return json.loads(data, object_pairs_hook=once)


def read_json(path):
    with open(path, "rb") as f:
        return parse_json(f.read(), path)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("step", choices=("check", "verify", "run"))
    parser.add_argument("freeze")
    parser.add_argument("repos", nargs="?")
    parser.add_argument("workdir", nargs="?")
    parser.add_argument("--archives")
    args = parser.parse_args(argv)
    wanted = {"check": 0, "verify": 1, "run": 2}[args.step]
    if sum(a is not None for a in (args.repos, args.workdir)) != wanted:
        parser.error(f"{args.step} takes {['FREEZE', 'FREEZE REPOS', 'FREEZE REPOS WORKDIR'][wanted]}")
    tool = HERE.parent.parent
    try:
        if args.step == "run":
            run(args.freeze, read_json(args.repos), args.workdir, args.archives, tool)
            return 0
        freeze = read_json(args.freeze)
        if args.step == "check":
            check(freeze)
        else:
            for project, (_, counts) in verify(freeze, read_json(args.repos), args.archives,
                                               tool).items():
                print(project, json.dumps(counts))
    except (ValueError, TypeError, KeyError, OSError) as e:
        print(f"refused: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
