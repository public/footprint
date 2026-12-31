#!/usr/bin/env python3
"""A dry run of freeze.py with the real builds, on a made-up project (see HANDOFF.md).

    python3 -I -B scripts/copy-exposures/rehearse.py DIR

DIR is a new directory. It writes there a synthetic repository, the manifest that freezes it at
this checkout's commit, and runs `freeze.py run`. It reads no real project and needs no network
(cargo must already have the dependencies). The checkout must have no changes.
"""
import calendar
import importlib.util
import json
import os
import pathlib
import subprocess
import sys
import time

HERE = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("freeze", HERE / "freeze.py")
freeze = importlib.util.module_from_spec(spec)
spec.loader.exec_module(freeze)

DAY = freeze.DAY
SNAPSHOT = "2026-06-01T00:00:00Z"
T = calendar.timegm(time.strptime(SNAPSHOT, "%Y-%m-%dT%H:%M:%SZ"))
BRANCH = "main"
REMOTE = "https://example.invalid/rehearsal/project.git"
CHANGES = 40


def total(name, step):
    return f"""def {name}(items, limit):
    total = 0
    seen = []
    for item in items:
        if item.kind == 'x' and item.value > limit:
            total += item.value * item.weight
            seen.append(item.name)
        elif item.value < 0:
            raise ValueError(item.name)
        else:
            total -= item.penalty
    total = max(total, limit + {step})
    return total, seen
"""


def repository(repo):
    # A git hook's GIT_DIR would send these commits to the caller's repository.
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.invalid",
               GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.invalid",
               GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")

    def git(*args, at=None):
        if at is not None:
            env.update(GIT_AUTHOR_DATE=f"@{at} +0000", GIT_COMMITTER_DATE=f"@{at} +0000")
        return subprocess.run(["git", "-C", str(repo), *args], check=True, env=env,
                              capture_output=True, text=True).stdout.strip()

    repo.mkdir()
    git("init", "-q", "-b", BRANCH)
    git("remote", "add", "origin", REMOTE)
    files = {f"{name}.py": total(f"total_{name}", 0) for name in "abc"}
    start = T - 420 * DAY
    for n in range(CHANGES):
        if n:
            # One copy of three is edited: the others are left out. Every fifth commit is a fix.
            name = "abc"[n % 3]
            files[f"{name}.py"] = total(f"total_{name}", n)
        files[f"extra_{n}.py"] = f"def value_{n}():\n    return {n}\n"
        for path, text in files.items():
            (repo / path).write_text(text)
        git("add", "-A")
        kind = "fix" if n % 5 == 4 else "feat"
        git("commit", "-q", "-m", f"{kind}: change {n}", at=start + n * 10 * DAY)
    return git("rev-parse", "HEAD")


def main(argv=None):
    args = sys.argv[1:] if argv is None else argv
    if len(args) != 1:
        print(__doc__, file=sys.stderr)
        return 2
    root = pathlib.Path(args[0]).resolve()
    tool = HERE.parent.parent
    root.mkdir(parents=True)
    head = repository(root / "project")
    revision = freeze.git(tool, "rev-parse", "HEAD")
    manifest = {
        "schema": freeze.SCHEMA,
        "revisions": dict.fromkeys(freeze.REVISIONS, revision),
        "fp_version": freeze.fp_version(tool),
        "seeds": freeze.SEEDS,
        "commands": freeze.COMMANDS,
        "archives": [],
        "projects": [{"id": "rehearsal/project", "remote": REMOTE, "default_branch": BRANCH,
                      "head": head, "pin": f"{head}\trefs/heads/{BRANCH}", "snapshot": SNAPSHOT,
                      "since": T - 425 * DAY, "until": T - 60 * DAY,
                      "max_changes": CHANGES}],
    }
    (root / "freeze.json").write_text(json.dumps(manifest, indent=1) + "\n")
    (root / "repos.json").write_text(json.dumps({"rehearsal/project": str(root / "project")}))
    status = freeze.main(["run", str(root / "freeze.json"), str(root / "repos.json"),
                          str(root / "work")])
    if status == 0:
        print((root / "work" / "view" / "receipt.json").read_text())
    return status


if __name__ == "__main__":
    sys.exit(main())
