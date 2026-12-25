#!/usr/bin/env python3
"""Generate the generated part of THIRD-PARTY-NOTICES.md (fp-8h5), after microforge's script.

The generated part holds, in this order:

1. Ported code and test layouts: third-party/sources.toml (projects whose code fp follows or
   whose tests it borrowed, each with repository, pinned commit, licence, the fp paths and how
   they follow it) and the licence texts in third-party/licenses/ (hash-checked).
2. The Rust standard library (the toolchain version and texts are committed data).
3. The crates linked into the release binary: `cargo metadata --filter-platform` and
   `cargo tree -e normal --target` for the release target (x86_64-unknown-linux-gnu; normal
   dependencies only, so crates used solely for builds or tests are left out), the licence files
   in the matching crates in Cargo's registry, the compiled source notices named in
   EXTRA_SOURCE_NOTICES, and third-party/crate-licences.toml for crates that ship no licence
   file. Where a crate offers a choice of licences, the one fp takes is chosen (MIT first, then
   Apache-2.0, then the other permissive licences, MPL-2.0 last) and only its texts are
   included. Identical texts are printed once with every crate and file they belong to.

--check regenerates all of it and fails when the file differs, when a crate has no licence
information, when a sources.toml entry has no commit or no path or lists a path that is missing,
or when a licence text no longer matches its recorded sha256. A toolchain other than the recorded
one only gives a WARNING (the runner's Rust is not ours to pin): compare the new release's
COPYRIGHT-library.html with the std texts in third-party/licenses/rust-std-*.txt and regenerate
with --std-compared (generating with another toolchain keeps the recorded version, with the same
warning, until then).

LIMIT: the script cannot notice that something was copied and nobody listed it in
third-party/sources.toml. Copied something? Add it there.

Usage: scripts/third-party-notices.py [--check] [--target TRIPLE] [--root DIR]
"""

import argparse
import difflib
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

try:
    import tomllib
except ImportError:  # Python before 3.11
    raise SystemExit("third-party-notices: needs Python 3.11 or later (tomllib)")

DEFAULT_ROOT = Path(__file__).resolve().parent.parent
BEGIN = "<!-- BEGIN GENERATED NOTICES: scripts/third-party-notices.py -->"
END = "<!-- END GENERATED NOTICES -->"
DEFAULT_TARGET = "x86_64-unknown-linux-gnu"

# Compiled source files whose notice is not in the crate's licence files. The text is read from
# the file itself so --check notices a changed or missing one. If a crate version changes, check
# its compiled C headers again (the four tree-sitter grammar crates have none: checked at
# fp-8h5 for go 0.25.0, python 0.25.0, rust 0.24.2 and typescript 0.23.2).
SQLITE_NOTICE = {
    "files": ["sqlite3/sqlite3.c"],
    "first_line": "SQLite (the amalgamation sqlite3/sqlite3.c, compiled in by libsqlite3-sys)",
    "start": "The author disclaims copyright to this source code.",
    "end": "never taking more than you give.",
}
EXTRA_SOURCE_NOTICES = {"libsqlite3-sys": [SQLITE_NOTICE]}

LICENSE_FILE = re.compile(r"^(licen[cs]e|copying|copyright|notice|unlicense)", re.IGNORECASE)

# Preferred licences when a crate's expression offers a choice.
PREFERENCE = {
    "MIT": 0,
    "Apache-2.0": 1,
    "BSD-2-Clause": 2,
    "BSD-3-Clause": 2,
    "ISC": 3,
    "Zlib": 4,
    "Unicode-3.0": 5,
    "Apache-2.0 WITH LLVM-exception": 6,
    "0BSD": 7,
    "BSL-1.0": 8,
    "Unlicense": 9,
    "CDLA-Permissive-2.0": 10,
    "MPL-2.0": 11,
}

CLASSES = ("translated", "copied", "rewritten", "idea")

# The standard library: committed texts (from the toolchain's share/doc/rust/licenses and
# COPYRIGHT-library.html at the version recorded in the notices).
STD_TEXTS = [
    ("", "Apache-2.0 OR MIT, taken under MIT", "Copyright (c) The Rust Project Developers (see https://thanks.rust-lang.org)", "rust-std-MIT.txt"),
    ("library/core/src/unicode", "Unicode-3.0", "Copyright © 1991-2024 Unicode, Inc.", "rust-std-Unicode-3.0.txt"),
    ("library/std/src/sync/mpmc", "MIT", "Copyright (c) 2019 The Crossbeam Project Developers", "rust-std-crossbeam-MIT.txt"),
]
STD_VERSION = re.compile(r"Rust toolchain ([0-9][0-9A-Za-z.+-]*)")


class Fail(Exception):
    pass


def fail(msg):
    raise SystemExit("third-party-notices: " + msg)


def read_text(path):
    text = path.read_text(encoding="utf-8")
    text = text.replace("\r\n", "\n").replace("\r", "\n")
    return text.rstrip() + "\n"


def sha(text):
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def file_sha(path):
    """The sha256 of the file's bytes, as sha256sum prints it."""
    return hashlib.sha256(path.read_bytes()).hexdigest()


def fence_for(text):
    longest = max((len(m.group(0)) for m in re.finditer(r"`+", text)), default=0)
    return "`" * max(3, longest + 1)


def fenced(text):
    fence = fence_for(text)
    return [f"{fence}text", text.rstrip("\n"), fence, ""]


def load_toml(path):
    if not path.is_file():
        fail(f"missing {path.name}")
    try:
        return tomllib.loads(path.read_text(encoding="utf-8"))
    except tomllib.TOMLDecodeError as e:
        fail(f"{path.name}: {e}")


# ---------------------------------------------------------------- ported code and test layouts


def check_sources(root, data):
    """Validate sources.toml; return the projects with their licence texts."""
    errors = []
    projects = []
    seen = set()
    for p in data.get("project", []):
        name = p.get("name") or "(no name)"
        if name in seen:
            errors.append(f"{name}: listed twice")
        seen.add(name)
        for key in ("repo", "licence"):
            if not p.get(key):
                errors.append(f"{name}: no {key}")
        if not re.fullmatch(r"[0-9a-f]{40}", p.get("commit", "")):
            errors.append(f"{name}: no commit (40 hex digits)")
        paths = p.get("path", [])
        if not paths:
            errors.append(f"{name}: no path")
        needs_text = False
        for entry in paths:
            rel = entry.get("path", "")
            if not rel:
                errors.append(f"{name}: a path entry without a path")
                continue
            if entry.get("class") not in CLASSES:
                errors.append(f"{name}: {rel}: class must be one of {', '.join(CLASSES)}")
            elif entry["class"] != "idea":
                needs_text = True
            if not (root / rel).exists():
                errors.append(f"{name}: path {rel} does not exist")
        text = None
        if p.get("licence_text"):
            tpath = root / p["licence_text"]
            if not tpath.is_file():
                errors.append(f"{name}: licence text {p['licence_text']} is missing")
            else:
                text = read_text(tpath)
                if not p.get("sha256"):
                    errors.append(f"{name}: no sha256 for {p['licence_text']}")
                elif file_sha(tpath) != p["sha256"]:
                    errors.append(
                        f"{name}: {p['licence_text']} does not match its recorded sha256 "
                        f"({file_sha(tpath)}); is it the text of the pinned commit?"
                    )
        elif needs_text:
            errors.append(f"{name}: has copied or rewritten paths but no licence_text")
        projects.append((p, text))
    if errors:
        fail("sources.toml:\n  " + "\n  ".join(errors))
    return projects


def sources_section(projects):
    out = ["## Ported code and test layouts", ""]
    out.append("Third-party projects whose code fp follows or whose tests it borrowed, with the")
    out.append("commit read, the licence and the paths in this repository (third-party/sources.toml).")
    out.append("`translated`: code translated line by line into another language; `copied`: the text,")
    out.append("or lines of it, is in the file; `rewritten`: the same cases and some identical lines,")
    out.append("with bodies written afresh; `idea`: the case or approach only, none of the project's text.")
    out.append("")
    with_text = [(p, t) for p, t in projects if t is not None]
    without = [(p, t) for p, t in projects if t is None]
    for p, text in sorted(with_text, key=lambda x: x[0]["name"].lower()):
        out.append(f"### {p['name']}")
        out.append("")
        out.extend(project_lines(p))
        out.append("")
        out.append("Licence text, from that commit:")
        out.append("")
        out.extend(fenced(text))
    if without:
        out.append("### Projects whose ideas only are followed")
        out.append("")
        out.append("No text of these projects is in this repository; they are named for the cases")
        out.append("and approaches fp follows.")
        out.append("")
        for p, _ in sorted(without, key=lambda x: x[0]["name"].lower()):
            out.append(f"#### {p['name']}")
            out.append("")
            out.extend(project_lines(p))
            out.append("")
    return out


def project_lines(p):
    out = [f"- Source: {p['repo']} at commit `{p['commit']}`"]
    lic = p["licence"]
    out.append(f"- Licence: {lic}")
    if p.get("copyright"):
        out.append(f"- {p['copyright']}")
    for entry in p["path"]:
        note = f": {entry['note']}" if entry.get("note") else ""
        out.append(f"- `{entry['path']}` ({entry['class']}){note}")
    if p.get("note"):
        out.append("")
        out.append(p["note"])
    return out


# ---------------------------------------------------------------- the standard library


def std_section(root, version):
    out = ["## Rust standard library", ""]
    out.append(f"The `fp` binary links the Rust standard library (Rust toolchain {version}). The")
    out.append("Rust Standard Library is dual-licensed under Apache-2.0 or MIT; fp takes it under MIT.")
    out.append("`library/backtrace` is Copyright (c) 2014 Alex Crichton, under the same terms.")
    out.append("")
    for where, lic, copyright, fname in STD_TEXTS:
        path = root / "third-party" / "licenses" / fname
        if not path.is_file():
            fail(f"missing {path.relative_to(root)}")
        text = read_text(path)
        out.append(f"### {'Rust standard library' if not where else '`' + where + '`'}: {lic}")
        out.append("")
        out.append(copyright)
        out.append("")
        out.extend(fenced(text))
    out.append("### Rust standard library out-of-tree crates")
    out.append("")
    out.append(f"The out-of-tree crates linked into the Rust {version} standard library are listed in that")
    out.append("release's `COPYRIGHT-library.html`. The toolchain installs it as")
    out.append("`share/doc/rust/COPYRIGHT-library.html`; a reader without the toolchain finds it in the")
    out.append(f"Rust {version} source distribution (`rustc-{version}-src.tar.xz` at")
    out.append("https://static.rust-lang.org/dist/, file `COPYRIGHT-library.html`).")
    out.append("")
    return out


def warning_for(recorded, live):
    return (
        f"WARNING: the notices record Rust toolchain {recorded} but rustc here is {live}: compare "
        "that release's COPYRIGHT-library.html with third-party/licenses/rust-std-*.txt, then run "
        "scripts/third-party-notices.py --std-compared"
    )


def live_toolchain():
    try:
        r = subprocess.run(["rustc", "-V"], text=True, capture_output=True)
        return r.stdout.split()[1] if r.returncode == 0 else None
    except (OSError, IndexError):
        return None


# ---------------------------------------------------------------- crates


def run(cmd, root, what):
    proc = subprocess.run(cmd, cwd=root, text=True, capture_output=True)
    if proc.returncode != 0:
        fail(f"{what} failed:\n" + proc.stderr.rstrip())
    return proc.stdout


def cargo_metadata(root, target):
    out = run(
        ["cargo", "metadata", "--locked", "--offline", "--format-version", "1",
         "--filter-platform", target],
        root, "cargo metadata",
    )
    return json.loads(out)


def normal_dependencies(root, meta, target):
    """Normal dependencies cargo actually links for target (features and cfg), by name+version."""
    out = run(
        ["cargo", "tree", "--locked", "--offline", "-e", "normal", "--target", target,
         "--prefix", "none", "--format", "{p}"],
        root, "cargo tree",
    )
    by_key = {(p["name"], p["version"]): p for p in meta["packages"]}
    packages = {p["id"]: p for p in meta["packages"]}
    top = packages[meta["resolve"]["root"]]
    root_key = (top["name"], top["version"])
    chosen = {}
    for line in out.splitlines():
        line = line.strip()
        if not line:
            continue
        m = re.match(r"^(\S+)\s+v(\S+)", line)
        if not m:
            fail(f"cannot read cargo tree line {line!r}")
        key = (m.group(1), m.group(2))
        if key == root_key:
            continue
        if key not in by_key:
            fail(f"cargo tree named unknown package {key}")
        chosen[key] = by_key[key]
    return sorted(chosen.values(), key=lambda p: (p["name"].lower(), p["name"], p["version"]))


def parse_license(expr):
    """Alternative sets of licence names from a small SPDX expression (OR: alternatives)."""
    tokens = re.findall(r"\(|\)|[^\s()/]+", expr.replace("/", " OR "))
    pos = 0

    def parse_or():
        nonlocal pos
        left = parse_and()
        while pos < len(tokens) and tokens[pos] == "OR":
            pos += 1
            left = left + parse_and()
        return left

    def parse_and():
        nonlocal pos
        left = parse_atom()
        while pos < len(tokens) and tokens[pos] == "AND":
            pos += 1
            right = parse_atom()
            left = [tuple(a + b) for a in left for b in right]
        return left

    def parse_atom():
        nonlocal pos
        if tokens[pos] == "(":
            pos += 1
            inner = parse_or()
            if pos >= len(tokens) or tokens[pos] != ")":
                raise ValueError(f"unclosed parenthesis in {expr!r}")
            pos += 1
            return inner
        name = tokens[pos]
        pos += 1
        if pos < len(tokens) and tokens[pos] == "WITH":
            pos += 1
            if pos >= len(tokens):
                raise ValueError(f"incomplete WITH in {expr!r}")
            name = name + " WITH " + tokens[pos]
            pos += 1
        return [(name,)]

    result = parse_or()
    if pos != len(tokens):
        raise ValueError(f"cannot parse licence expression {expr!r}")
    return result


def choose_license(expr):
    choices = parse_license(expr)

    def score(choice):
        return tuple(sorted((PREFERENCE.get(lic, 100) for lic in choice), reverse=True))

    chosen = min(choices, key=score)
    return " AND ".join(chosen), set(chosen)


# What a licence text says, for a plain LICENSE or COPYING file (checked in this order).
TEXT_SIGNATURES = [
    ("Apache-2.0 WITH LLVM-exception", r"Apache License.*Version 2\.0.*LLVM Exceptions"),
    ("Apache-2.0", r"Apache License\s+Version 2\.0"),
    ("MPL-2.0", r"Mozilla Public License,? (Version|v\.) 2\.0"),
    ("Unicode-3.0", r"UNICODE (LICENSE V3|TERMS OF USE)|Unicode, Inc\."),
    ("BSL-1.0", r"Boost Software License"),
    ("CDLA-Permissive-2.0", r"Community Data License Agreement"),
    ("Unlicense", r"free and unencumbered software released into the public domain"),
    ("Zlib", r"Permission is granted to anyone to use this software for any purpose,? including commercial"),
    ("ISC", r"Permission to use, copy, modify, and(/or)? distribute this software for any\s+purpose with or without fee"),
    ("0BSD", r"Permission to use, copy, modify, and/or distribute this software for any purpose with or without fee is hereby granted\.\s*THE SOFTWARE IS PROVIDED"),
    ("BSD-3-Clause", r"Redistribution and use in source and binary forms.*Neither the name"),
    ("BSD-2-Clause", r"Redistribution and use in source and binary forms"),
    ("MIT", r"Permission is hereby granted, free of charge, to any person obtaining a copy"),
]


def license_by_text(text):
    flat = re.sub(r"\s+", " ", text)
    for kind, pattern in TEXT_SIGNATURES:
        if re.search(pattern, flat, re.S | re.I if kind in ("MIT", "Zlib", "ISC") else re.S):
            return kind
    return None


def classify_license_file(rel, text):
    name = Path(rel).name.lower()
    if name.startswith("notice") or name.startswith("copyright") or "third-party" in name:
        return None
    if "llvm" in name:
        return "Apache-2.0 WITH LLVM-exception"
    if "apache" in name or "boring" in name:
        return "Apache-2.0"
    if "mit" in name and re.search(r"(^|[-_.])mit([-_.]|$)", name):
        return "MIT"
    if "bsd-2" in name:
        return "BSD-2-Clause"
    if "bsd-3" in name or name == "license-bsd":
        return "BSD-3-Clause"
    if "isc" in name or "other-bits" in name:
        return "ISC"
    if "zlib" in name:
        return "Zlib"
    if "unicode" in name:
        return "Unicode-3.0"
    if "0bsd" in name:
        return "0BSD"
    if "boost" in name:
        return "BSL-1.0"
    if "unlicense" in name:
        return "Unlicense"
    if "cdla" in name:
        return "CDLA-Permissive-2.0"
    if re.search(r"Mozilla Public License", text, re.I):
        return "MPL-2.0"
    # A generic LICENSE/COPYING is kept (the crate's notice or the chosen licence's text), unless
    # it is a copyleft licence the crate does not choose.
    if re.search(r"GNU (GENERAL|LESSER|AFFERO) PUBLIC LICENSE|Eclipse Public License", text, re.I):
        return "copyleft-not-chosen"
    return None


def selected_license_files(package, chosen_set):
    crate_dir = Path(package["manifest_path"]).parent
    candidates = set()
    for path in sorted(crate_dir.rglob("*")):
        if LICENSE_FILE.match(path.name) and path.is_file():
            candidates.add(path.relative_to(crate_dir).as_posix())
    license_file = package.get("license_file")
    if license_file and (crate_dir / license_file).is_file():
        candidates.add(license_file)
    selected = []
    kinds = set()
    unrecognised = []
    for rel in sorted(candidates):
        text = (crate_dir / rel).read_text(encoding="utf-8", errors="replace")
        kind = classify_license_file(rel, text)
        if kind == "copyleft-not-chosen":
            continue
        if kind is not None and kind not in chosen_set:
            continue
        if kind is None:
            # A plain LICENSE or COPYING is kept; the licence its text says it is counts for the
            # chosen one. One that is none of them is named if the chosen one is missing.
            kind = license_by_text(text)
            if kind is None and not re.match(r"^(licen[cs]e|copying|unlicense)", Path(rel).name, re.I):
                kind = "other"
            elif kind is None:
                unrecognised.append(rel)
        if kind is not None:
            kinds.add(kind)
        selected.append(rel)
    return crate_dir, sorted(candidates), selected, kinds, unrecognised


def extra_source_entries(package, crate_dir):
    out = []
    for spec in EXTRA_SOURCE_NOTICES.get(package["name"], []):
        for rel in spec["files"]:
            path = crate_dir / rel
            label = f"{package['name']} {rel}"
            try:
                text = path.read_text(encoding="utf-8", errors="replace")
            except OSError as e:
                fail(f"missing compiled source file {label}: {e}")
            start = text.find(spec["start"])
            end = text.find(spec["end"], start) if start >= 0 else -1
            if start < 0 or end < 0:
                fail(f"{label} no longer holds the notice {spec['start']!r}")
            block = text[start:end + len(spec["end"])]
            lines = [re.sub(r"^\*+\s?", "", ln.strip()) for ln in block.splitlines()]
            body = spec["first_line"] + ":\n\n" + "\n".join(lines).rstrip() + "\n"
            out.append((package["name"], package["version"], rel, body))
    return out


def collect(root, meta, target, crate_data):
    crates, entries, errors = [], [], []
    extra = {}
    for e in crate_data.get("crate", []):
        key = (e.get("name"), e.get("version"))
        if not all(key) or not e.get("licence"):
            errors.append(f"crate-licences.toml: an entry needs name, version and licence: {e}")
            continue
        if not (e.get("text") or e.get("same_as")):
            errors.append(f"crate-licences.toml: {key[0]} {key[1]}: needs text or same_as")
        if not e.get("source"):
            errors.append(f"crate-licences.toml: {key[0]} {key[1]}: no source")
        extra[key] = e
    packages = normal_dependencies(root, meta, target)
    linked = {(p["name"], p["version"]) for p in packages}
    for key in extra:
        if key not in linked:
            errors.append(
                f"crate-licences.toml: {key[0]} {key[1]} is not linked (removed, or another "
                "version now): check the entry again or delete it"
            )
    files_of = {}
    mpl = []
    for package in packages:
        name, version = package["name"], package["version"]
        license_field = package.get("license")
        problems = []
        if not license_field:
            problems.append("no licence field")
            chosen_text, chosen_set = "", set()
        else:
            chosen_text, chosen_set = choose_license(license_field)
        crate_dir, all_files, files, kinds, unrecognised = selected_license_files(package, chosen_set)
        files_of[(name, version)] = (crate_dir, files)
        record = {"name": name, "version": version, "license": chosen_text, "files": files}
        if "MPL-2.0" in chosen_set:
            mpl.append(package)
        if all_files and not files:
            problems.append("no licence file for the chosen licence")
        missing = sorted(chosen_set - kinds) if files and license_field else []
        if missing and license_field:
            problems.append(
                "no licence file recognisable as " + ", ".join(missing)
                + (f" ({', '.join(unrecognised)} is not recognisable as any licence)" if unrecognised else "")
            )
        if not all_files:
            problems.append("no licence file")
        if problems:
            e = extra.get((name, version))
            if e is None:
                errors.append(
                    f"{name} {version}: " + ", ".join(problems)
                    + " (add an entry to third-party/crate-licences.toml, with where the text is from)"
                )
                continue
            if e.get("text"):
                tpath = root / e["text"]
                if not tpath.is_file():
                    errors.append(f"{name} {version}: {e['text']} is missing")
                    continue
                text = read_text(tpath)
                if file_sha(tpath) != e.get("sha256"):
                    errors.append(f"{name} {version}: {e['text']} does not match its sha256 ({file_sha(tpath)})")
                    continue
                entries.append((name, version, e["text"], text))
            else:
                other = next((k for k in files_of if k[0] == e["same_as"]), None)
                if other is None or not files_of[other][1]:
                    errors.append(f"{name} {version}: same_as {e['same_as']} has no licence file")
                    continue
                for rel in files_of[other][1]:
                    entries.append((name, version, f"{other[0]} {other[1]}: {rel}",
                                    read_text(files_of[other][0] / rel)))
            record["license"] = e["licence"]
            record["files"] = []
        else:
            if (name, version) in extra:
                errors.append(f"crate-licences.toml: {name} {version} ships a licence file now: delete the entry")
            for rel in files:
                entries.append((name, version, rel, read_text(crate_dir / rel)))
        entries.extend(extra_source_entries(package, crate_dir))
        crates.append(record)
    if errors:
        fail("incomplete crate licence information:\n  " + "\n  ".join(errors))
    return crates, entries, mpl


def crates_section(root, meta, target, crate_data):
    crates, entries, mpl = collect(root, meta, target, crate_data)
    groups = {}
    for name, version, rel, text in entries:
        group = groups.setdefault(sha(text), {"text": text, "uses": []})
        group["uses"].append((name, version, rel))

    def use_key(use):
        return (use[0].lower(), use[0], use[1], use[2])

    ordered = sorted(groups.values(), key=lambda g: min(use_key(u) for u in g["uses"]))
    out = [f"## Crates linked into `fp`", ""]
    out.append("Generated by `scripts/third-party-notices.py` from `cargo metadata` and")
    out.append(f"`cargo tree -e normal --target {target}` (the target of the released binary),")
    out.append("the licence files in Cargo's registry, `third-party/crate-licences.toml` for crates")
    out.append("that ship none, and the compiled source notices named here. Normal dependencies only:")
    out.append("crates reached only through build or dev dependencies, or only for other targets, are")
    out.append("not linked into the binary. Where a crate offers a choice of licences, the Licence")
    out.append("column names the one fp takes.")
    out.append("")
    out.append("| Crate | Version | Licence |")
    out.append("| --- | --- | --- |")
    for c in crates:
        lic = c["license"].replace("|", r"\|")
        out.append(f"| `{c['name']}` | {c['version']} | `{lic}` |")
    out.append("")
    if mpl:
        patched = re.search(r"^\s*\[(patch|replace)", (root / "Cargo.toml").read_text(encoding="utf-8"), re.M)
        if patched:
            fail("Cargo.toml has [patch] or [replace]: the MPL-2.0 source pointers below would be wrong")
        out.append("### Source of MPL-2.0 crates")
        out.append("")
        out.append("These crates are used as published, unmodified by fp. Their source, in the version")
        out.append("linked, is at:")
        out.append("")
        for p in mpl:
            repo = p.get("repository")
            if not repo:
                fail(f"{p['name']} {p['version']} is MPL-2.0 and names no repository")
            out.append(f"- `{p['name']}` {p['version']}: {repo} and https://crates.io/crates/{p['name']}/{p['version']}")
        out.append("")
    out.append("### Licence texts")
    out.append("")
    out.append("Each distinct text appears once, with every crate and file it comes from.")
    out.append("")
    for i, group in enumerate(ordered, 1):
        uses = sorted(group["uses"], key=use_key)
        names = sorted({Path(rel.split(": ")[-1]).name for _, _, rel in uses})
        out.append(f"#### Licence text {i}: {', '.join(names)}")
        out.append("")
        for name, version, rel in uses:
            out.append(f"- `{name}` {version} (`{rel}`)")
        out.append("")
        out.extend(fenced(group["text"]))
    return out, len(crates)


# ---------------------------------------------------------------- the file


def generated(root, target, version):
    projects = check_sources(root, load_toml(root / "third-party" / "sources.toml"))
    crate_data = load_toml(root / "third-party" / "crate-licences.toml")
    out = sources_section(projects) + std_section(root, version)
    crate_lines, count = crates_section(root, cargo_metadata(root, target), target, crate_data)
    out += crate_lines
    return "\n".join(out).rstrip("\n") + "\n", count


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", action="store_true", help="fail if THIRD-PARTY-NOTICES.md is out of date")
    parser.add_argument("--target", default=DEFAULT_TARGET, help=f"target triple (default {DEFAULT_TARGET})")
    parser.add_argument(
        "--std-compared", action="store_true",
        help="record the toolchain here as the std texts' version: say so only after comparing that "
             "release's COPYRIGHT-library.html with third-party/licenses/rust-std-*.txt",
    )
    parser.add_argument("--root", type=Path, default=DEFAULT_ROOT, help="the repository (default: this script's)")
    args = parser.parse_args()
    root = args.root.resolve()
    notices = root / "THIRD-PARTY-NOTICES.md"
    doc = notices.read_text(encoding="utf-8")
    if doc.count(BEGIN) != 1 or doc.count(END) != 1 or doc.index(END) < doc.index(BEGIN):
        fail(f"{notices.name} must contain one BEGIN and one END marker, in that order")
    start = doc.index(BEGIN) + len(BEGIN)
    end = doc.index(END)
    live = live_toolchain()
    recorded = STD_VERSION.search(doc[start:end])
    if args.check:
        if not recorded:
            fail(f"{notices.name} records no Rust toolchain version; run scripts/third-party-notices.py")
        version = recorded.group(1)
    elif recorded and not args.std_compared:
        # Generating with another toolchain does not make the std texts current: nobody compared them.
        version = recorded.group(1)
    else:
        if not live:
            fail("rustc is not available to name the toolchain version")
        version = live
    section, count = generated(root, args.target, version)
    updated = doc[:start] + "\n" + section + doc[end:]
    if args.check:
        if updated != doc:
            diff = list(difflib.unified_diff(doc.splitlines(), updated.splitlines(), "recorded", "now", n=0, lineterm=""))
            shown = [ln for ln in diff if not ln.startswith(("---", "+++", "@@"))][:40]
            fail(f"{notices.name} is out of date; run scripts/third-party-notices.py\n  " + "\n  ".join(shown))
        print(f"{notices.name}: up to date ({count} crates for {args.target})")
        if live != version:
            print(warning_for(version, live))
        return
    notices.write_text(updated, encoding="utf-8")
    print(f"wrote {notices.name} ({count} crates for {args.target})")
    if live != version:
        print(warning_for(version, live))


if __name__ == "__main__":
    main()
