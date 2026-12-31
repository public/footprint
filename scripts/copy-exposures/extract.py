#!/usr/bin/env python3
"""Extract the parent-snapshot exposures of research note 51 from a repository's history.

    python3 -I -B scripts/copy-exposures/extract.py REPO HEAD OUT [--since UNIX] [--until UNIX]

HEAD is a full commit id. OUT is written only when the whole run succeeds and passes check.py.
Builds and runs examples/copy-exposures.rs from the checkout this script is in (offline: cargo
must already have the dependencies). Nothing after a change is read to say anything about it.
"""
import argparse
import os
import pathlib
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("repo")
    parser.add_argument("head")
    parser.add_argument("out")
    parser.add_argument("--since", type=int)
    parser.add_argument("--until", type=int)
    args = parser.parse_args(argv)
    arguments = [os.path.abspath(args.repo), args.head]
    for name in ("since", "until"):
        value = getattr(args, name)
        if value is not None:
            arguments += [f"--{name}", str(value)]
    return run("copy-exposures", arguments, args.out)


def run(example, arguments, out):
    """Write `example`'s checked output to `out`, or nothing; the exit status."""
    out = pathlib.Path(out).resolve()
    part = out.with_name(out.name + ".part")
    command = ["cargo", "run", "--release", "--locked", "--offline", "--quiet",
               "--manifest-path", str(ROOT / "Cargo.toml"), "--example", example, "--",
               *arguments]
    with open(part, "wb") as f:
        # cargo reads .cargo/config.toml from its working directory up: never the measured one's.
        status = subprocess.run(command, stdout=f, cwd=ROOT).returncode
    if status == 0:
        status = subprocess.run([sys.executable, "-I", "-B", str(HERE / "check.py"),
                                 str(part)]).returncode
    if status != 0:
        print(f"not written: the partial output is {part}", file=sys.stderr)
        return 1
    os.replace(part, out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
