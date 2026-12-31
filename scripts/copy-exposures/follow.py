#!/usr/bin/env python3
"""Follow chosen functions of parent snapshots through a repository's history (note 51).

    python3 -I -B scripts/copy-exposures/follow.py REPO END OBSERVED REQUESTS OUT

END is the full id of the last commit to read and OBSERVED the Unix time it was the head at.
REQUESTS is JSON lines, one function each (see README.md). OUT is written only when the whole
run succeeds and passes check.py. It builds examples/follow-functions.rs as extract.py does.
"""
import argparse
import importlib.util
import os
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("repo")
    parser.add_argument("end")
    parser.add_argument("observed", type=int)
    parser.add_argument("requests")
    parser.add_argument("out")
    args = parser.parse_args(argv)
    # Loaded by its path: -I leaves this script's directory off the import path.
    spec = importlib.util.spec_from_file_location("extract", HERE / "extract.py")
    extract = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(extract)
    return extract.run("follow-functions", [os.path.abspath(args.repo), args.end,
                                            str(args.observed), os.path.abspath(args.requests)],
                       args.out)


if __name__ == "__main__":
    sys.exit(main())
