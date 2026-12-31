#!/usr/bin/env python3
"""Write the pre-outcome covariates of research note 51's H1-H4, one JSON line per change.

    covariates.py DUMP PRS CLONE HEAD OUT --project NAME [--fp FP]

See README.md for the inputs and the fields. Nothing here reads a commit after a change, a review
or a review comment, and OUT holds no message, name, address or pull request text.
"""

import argparse
import importlib.machinery
import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile

# What note 51's blinded copy of a dump keeps. Any other key may carry an outcome.
BLINDED = {"change", "time", "values", "change_measures"}
SIZES = ("patch_lines", "code_files_changed", "modules_spanned")


class Refused(Exception):
    pass


def load_join():
    """scripts/github-prs/join, for its pull request join and agent rules."""
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "github-prs", "join")
    loader = importlib.machinery.SourceFileLoader("github_prs_join", path)
    module = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
    sys.dont_write_bytecode = True
    loader.exec_module(module)
    return module


def run(args, **kwargs):
    p = subprocess.run(args, capture_output=True, text=True, **kwargs)
    if p.returncode:
        raise Refused(f"{args[0]} failed: {p.stderr.strip()}")
    return p.stdout


def read_blinded(path):
    rows, seen = [], set()
    with open(path, encoding="utf-8") as f:
        for number, line in enumerate(f, 1):
            if not line.strip():
                continue
            row = json.loads(line)
            extra = sorted(set(row) - BLINDED)
            if extra:
                raise Refused(f"{path}:{number}: not a blinded dump: it has {', '.join(extra)}")
            if not re.fullmatch(r"[0-9a-f]{40,64}", str(row.get("change"))):
                raise Refused(f"{path}:{number}: change is not a full commit id")
            if row["change"] in seen:
                raise Refused(f"{path}:{number}: change {row['change']} is listed twice")
            seen.add(row["change"])
            rows.append(row)
    return rows


def first_parent_commits(fp, clone, head):
    """fp's own record of each first-parent commit up to head: its fix and bot rules."""
    out = run([fp, "mine", "git", clone, "--", "--first-parent", head],
              env={**os.environ, "FP_CACHE_DIR": "off"})
    return {r["commit"]: r for r in map(json.loads, out.splitlines())}


def covariates(dump, prs, clone, head, project, fp="fp"):
    join = load_join()
    rows = read_blinded(dump)
    if not re.fullmatch(r"[0-9a-f]{40,64}", head):
        raise Refused("HEAD is not a full commit id")
    # join takes a commit it can't read for one with no marker, so the history must be whole.
    if run(["git", "-C", clone, "rev-parse", "--is-shallow-repository"]).strip() != "false":
        raise Refused(f"{clone} is a shallow clone")
    commits = first_parent_commits(fp, clone, head)
    for row in rows:
        if row["change"] not in commits:
            raise Refused(f"change {row['change']} is not on the first-parent history of {head}")

    # join reads reviews and review comments from the directory it is given: give it one that
    # holds the pull requests alone, and only the ids of the changes.
    with tempfile.TemporaryDirectory() as tmp:
        package = os.path.join(tmp, "package")
        os.mkdir(package)
        os.symlink(os.path.abspath(prs), os.path.join(package, "prs.jsonl.gz"))
        ids = os.path.join(tmp, "ids.jsonl")
        with open(ids, "w", encoding="utf-8") as f:
            for row in rows:
                f.write(json.dumps({"change": row["change"]}) + "\n")
        joined = join.join_data(ids, package, clone)["rows"]
    bots = {p.get("number") for p in join.gz_rows(prs) if join.is_bot(p.get("author"))}

    out = []
    for row, j in zip(rows, joined):
        commit = commits[row["change"]]
        values = row.get("values") or {}
        out.append({
            "project": project,
            "change": row["change"],
            **{k: values.get(k) for k in SIZES},
            "pr_join": j["join"] or "unjoined",
            "agent_rule": j["rule"],
            "commit_bot": commit.get("bot", False),
            "pr_bot": None if j["pr"] is None else j["pr"] in bots,
            "fix": commit.get("fix", "none"),
        })
    return out


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    for name in ("dump", "prs", "clone", "head", "out"):
        parser.add_argument(name, metavar=name.upper())
    parser.add_argument("--project", required=True)
    parser.add_argument("--fp", default="fp")
    a = parser.parse_args(argv)
    try:
        rows = covariates(a.dump, a.prs, a.clone, a.head, a.project, a.fp)
    except (Refused, OSError, ValueError) as e:
        print(f"covariates: {e}", file=sys.stderr)
        return 1
    partial = a.out + ".partial"
    with open(partial, "w", encoding="utf-8") as f:
        for row in rows:
            f.write(json.dumps(row) + "\n")
    os.replace(partial, a.out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
