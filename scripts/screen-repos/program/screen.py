#!/usr/bin/env python3
"""Screen GitHub repositories as candidates for fp's research (fp-2bz.9): one JSON line per
repository on stdout. Meant to run in a wicket box whose egress injects a read-only token
toward api.github.com (manifest.yaml); it never sees the token. Reads repos.txt (owner/name per
line, # comments)."""

import json
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

API = "https://api.github.com"
CODE = {"Rust", "Python", "TypeScript", "JavaScript", "Go"}
TRAILER = re.compile(r"^co-authored-by:\s*(.+)$", re.I | re.M)
AGENTS = ("claude", "copilot", "codex", "cursor", "devin", "jules", "openhands", "aider",
          "gemini", "[bot]", "agent")


def get(path, params=None):
    url = API + path + ("?" + urllib.parse.urlencode(params) if params else "")
    for attempt in range(6):
        req = urllib.request.Request(url, headers={"Accept": "application/vnd.github+json",
                                                   "User-Agent": "fp-screen"})
        try:
            with urllib.request.urlopen(req, timeout=60) as r:
                return json.load(r)
        except urllib.error.HTTPError as e:
            if e.code in (403, 429, 500, 502, 503, 504) and attempt < 5:
                time.sleep(30 * (attempt + 1))  # rate limits and GitHub's transient errors
                continue
            if e.code in (404, 409, 422, 451):
                return None
            raise
        except OSError:
            time.sleep(5 * (attempt + 1))
    return None


def count(q):
    d = get("/search/issues", {"q": q, "per_page": 1})
    time.sleep(2.2)  # search: 30 requests a minute
    return d.get("total_count") if d else None


def screen(repo):
    r = get(f"/repos/{repo}")
    if not r:
        return {"repo": repo, "error": "not found"}
    langs = get(f"/repos/{repo}/languages") or {}
    total = sum(langs.values()) or 1
    out = {
        "repo": repo,
        "full_name": r.get("full_name"),
        "stars": r.get("stargazers_count"),
        "licence": (r.get("license") or {}).get("spdx_id"),
        "created": r.get("created_at"),
        "pushed": r.get("pushed_at"),
        "archived": r.get("archived"),
        "size_kb": r.get("size"),
        "languages": {k: round(v / total, 3) for k, v in sorted(langs.items(), key=lambda kv: -kv[1])[:6]},
        "fp_code_share": round(sum(v for k, v in langs.items() if k in CODE) / total, 3),
        "markdown_share": round(langs.get("Markdown", 0) / total, 3),
        "has_issues": r.get("has_issues"),
    }
    out["prs"] = count(f"repo:{repo} is:pr")
    out["prs_merged"] = count(f"repo:{repo} is:pr is:merged")
    out["prs_closed_unmerged"] = count(f"repo:{repo} is:pr is:closed is:unmerged")
    out["issues"] = count(f"repo:{repo} is:issue")
    labels = get(f"/repos/{repo}/labels", {"per_page": 100}) or []
    out["bug_labels"] = [l["name"] for l in labels if re.search(r"bug|regression|defect", l["name"], re.I)]
    out["bug_issues"] = count(f"repo:{repo} is:issue label:bug") if any(l.lower() == "bug" for l in out["bug_labels"]) else None
    pulls = get(f"/repos/{repo}/pulls", {"state": "closed", "per_page": 20, "sort": "updated", "direction": "desc"}) or []
    reviewed = 0
    for p in pulls[:10]:
        rv = get(f"/repos/{repo}/pulls/{p['number']}/reviews", {"per_page": 30}) or []
        reviewed += bool(rv)
    out["sample_prs_reviewed"] = f"{reviewed}/{min(len(pulls), 10)}"
    commits = get(f"/repos/{repo}/commits", {"per_page": 100}) or []
    trailers, authors = {}, {}
    for c in commits:
        msg = (c.get("commit") or {}).get("message", "")
        for t in TRAILER.findall(msg):
            name = t.split("<")[0].strip().lower()
            trailers[name] = trailers.get(name, 0) + 1
        login = ((c.get("author") or {}) or {}).get("login") or (c.get("commit") or {}).get("author", {}).get("name", "")
        authors[login] = authors.get(login, 0) + 1
    agentish = lambda s: any(a in (s or "").lower() for a in AGENTS)
    out["sample_commits"] = len(commits)
    out["agent_trailer_commits"] = sum(1 for c in commits if any(agentish(t) for t in TRAILER.findall((c.get("commit") or {}).get("message", ""))))
    out["agent_author_commits"] = sum(n for a, n in authors.items() if agentish(a))
    out["top_trailers"] = sorted(trailers.items(), key=lambda kv: -kv[1])[:5]
    out["top_authors"] = sorted(authors.items(), key=lambda kv: -kv[1])[:5]
    return out


def main():
    repos = [l.split("#")[0].strip() for l in open(sys.argv[1] if len(sys.argv) > 1 else "repos.txt")]
    for repo in [r for r in repos if r]:
        try:
            print(json.dumps(screen(repo)), flush=True)
        except Exception as e:  # one repo's failure isn't the screen's
            print(json.dumps({"repo": repo, "error": str(e)[:200]}), flush=True)
    print(json.dumps({"done": True}), flush=True)


if __name__ == "__main__":
    main()
