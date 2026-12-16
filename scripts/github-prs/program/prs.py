"""Pull requests, issues and comments of GitHub repositories through the REST API, as JSON lines.

    prs.py list REPOS_FILE [MAX_PAGES]     every pull request, issue and comment
    prs.py reviews NUMBERS_FILE            each listed pull request's reviews (repo#N per line)

Run in the wicket box of manifest.yaml: it reaches only GET api.github.com/repos/**, whose
egress adds the read-only token. REPOS_FILE lists owner/name per line. MAX_PAGES (of 100) caps
each listing, for a probe.

`list` writes, per repository: a "pr" line per pull request (author and whether a bot, branches
and commits, state and times, labels, the issues its description says it closes), an "issue"
line per issue (labels, times), and one "talk" line per pull request summing its comments and
inline review comments by author. `reviews` writes a "reviews" line per pull request: each
review's author, whether a bot, and state. Lines carry no text beyond titles.
"""

import http.client
import json
import re
import sys
import time
import urllib.error
import urllib.request

API = "https://api.github.com"
CLOSES = re.compile(r"\b(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?)\s*:?\s+#(\d+)", re.I)


def get(path):
    for attempt in range(8):
        req = urllib.request.Request(API + path, headers={"Accept": "application/vnd.github+json",
                                                          "User-Agent": "fp-github-prs"})
        try:
            with urllib.request.urlopen(req, timeout=120) as r:
                return json.load(r)
        except urllib.error.HTTPError as e:
            if e.code in (403, 429):
                reset = e.headers.get("X-RateLimit-Reset")
                wait = int(reset) - time.time() + 10 if reset and e.headers.get("X-RateLimit-Remaining") == "0" else 60 * (attempt + 1)
                time.sleep(max(wait, 10))
                continue
            if e.code in (500, 502, 503, 504):
                time.sleep(30 * (attempt + 1))
                continue
            if e.code in (404, 410, 422):
                return None
            raise
        except (OSError, http.client.HTTPException, ValueError):
            # A dropped connection, a response cut short (IncompleteRead) or truncated JSON.
            time.sleep(10 * (attempt + 1))
    raise RuntimeError(f"gave up on {path}")


def pages(path, max_pages):
    sep = "&" if "?" in path else "?"
    for page in range(1, (max_pages or 10**6) + 1):
        items = get(f"{path}{sep}per_page=100&page={page}") or []
        yield from items
        if len(items) < 100:
            return


def who(u):
    return {"login": (u or {}).get("login"), "bot": (u or {}).get("type") == "Bot"}


def emit(**row):
    print(json.dumps(row), flush=True)


def listing(repo, max_pages):
    for p in pages(f"/repos/{repo}/pulls?state=all&sort=created&direction=asc", max_pages):
        emit(kind="pr", repo=repo, number=p["number"], title=p["title"], state=p["state"],
             draft=p.get("draft"), created=p["created_at"], closed=p["closed_at"],
             merged_at=p["merged_at"], author=who(p["user"]), head_ref=p["head"]["ref"],
             head=p["head"]["sha"], base_ref=p["base"]["ref"], base=p["base"]["sha"],
             merge_commit=p.get("merge_commit_sha"), labels=[l["name"] for l in p["labels"]],
             closes=sorted({int(n) for n in CLOSES.findall(p.get("body") or "")}))
    for i in pages(f"/repos/{repo}/issues?state=all&sort=created&direction=asc", max_pages):
        if "pull_request" in i:
            continue
        emit(kind="issue", repo=repo, number=i["number"], title=i["title"], state=i["state"],
             created=i["created_at"], closed=i["closed_at"], author=who(i["user"]),
             labels=[l["name"] for l in i["labels"]])
    talk = {}
    for path, key in ((f"/repos/{repo}/issues/comments?sort=created&direction=asc", "comments"),
                      (f"/repos/{repo}/pulls/comments?sort=created&direction=asc", "review_comments")):
        for c in pages(path, max_pages):
            url = c.get("issue_url") or c.get("pull_request_url") or ""
            n = int(url.rsplit("/", 1)[-1]) if url else None
            t = talk.setdefault(n, {"comments": {}, "review_comments": {}})
            login = (c.get("user") or {}).get("login")
            tag = f"{login}[bot]" if (c.get("user") or {}).get("type") == "Bot" and not str(login).endswith("[bot]") else login
            t[key][tag] = t[key].get(tag, 0) + 1
    for n, t in sorted(talk.items(), key=lambda kv: kv[0] or 0):
        emit(kind="talk", repo=repo, number=n, **t)


def reviews(numbers_file):
    for line in open(numbers_file):
        line = line.strip()
        if not line:
            continue
        repo, n = line.split("#")
        rs = list(pages(f"/repos/{repo}/pulls/{n}/reviews", None))
        emit(kind="reviews", repo=repo, number=int(n),
             reviews=[{**who(r["user"]), "state": r["state"]} for r in rs])


def main():
    if len(sys.argv) < 3 or sys.argv[1] not in ("list", "reviews"):
        sys.exit(__doc__)
    if sys.argv[1] == "reviews":
        reviews(sys.argv[2])
    else:
        max_pages = int(sys.argv[3]) if len(sys.argv) > 3 else None
        for line in open(sys.argv[2]):
            repo = line.split("#")[0].strip()
            if repo:
                listing(repo, max_pages)
                emit(kind="done", repo=repo)
    emit(kind="end")


if __name__ == "__main__":
    main()
