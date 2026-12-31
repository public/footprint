#!/usr/bin/env python3
"""The history before each change of the functions its exposure names (note 51).

    python3 -I -B scripts/copy-exposures/history.py REPO EXPOSURES OUT

EXPOSURES is a file of extract.py for REPO. OUT, fp-copy-history/1 as match.py reads it, is
written only when the whole run succeeds and passes check.py; the unknown functions are counted
by reason on standard error. It builds examples/copy-history.rs as extract.py does.
"""
import argparse
import importlib.util
import os
import pathlib
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("repo")
    parser.add_argument("exposures")
    parser.add_argument("out")
    args = parser.parse_args(argv)
    checked = subprocess.run([sys.executable, "-I", "-B", str(HERE / "check.py"), args.exposures])
    if checked.returncode != 0:
        print("not written: the exposure file does not pass check.py", file=sys.stderr)
        return 1
    # Loaded by its path: -I leaves this script's directory off the import path.
    spec = importlib.util.spec_from_file_location("extract", HERE / "extract.py")
    extract = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(extract)
    return extract.run("copy-history", [os.path.abspath(args.repo),
                                        os.path.abspath(args.exposures)], args.out)


if __name__ == "__main__":
    sys.exit(main())
