"""Pull requests, issues, comments and reviews of GitHub repositories, with their text.

    text.py REPOS_FILE [reviews | reviews=N | reviews_since=YYYY-MM-DD] [only=FILE,...] [MAX_PAGES]

Run in the wicket box of ../text.yaml: it reaches only GET api.github.com/repos/**, whose egress
adds the read-only token. REPOS_FILE lists owner/name per line. For each repository it writes,
under /workspace/out/OWNER__NAME/, gzipped JSON lines (wicket's log would cut long lines, so the
text goes to files; copy them out of the run's workspace before wicket removes it):

  prs.jsonl.gz              every pull request: author (and whether a bot), branches, base,
                            head and merge commits, state and times, labels, description
  issues.jsonl.gz           every issue: author, state and times, labels, body
  comments.jsonl.gz         every conversation comment on an issue or pull request: author,
                            times, body
  review_comments.jsonl.gz  every inline review comment: author, times, file, lines, the hunk
                            it sits on, the comment it replies to, its review, body
  reviews.jsonl.gz          with `reviews`: each pull request's reviews (author, state, time,
                            body); `reviews=N` fetches them for N pull requests at random (seed
                            20261211), for a repository too big for one request per pull request;
                            `reviews_since=DATE` fetches every review of the pull requests
                            created on or after DATE

`only=issues,comments` writes only those files (names without .jsonl.gz), to redo some of a
repository. Issues and issue comments are read in windows by update time: GitHub stops paging
those listings (issues after 100 pages, comments after 300). Each file is written as NAME.part and renamed
when complete. A page GitHub keeps failing is fetched as pages of 10, then one item at a
time; an item that still fails is a row {"skipped": true, "listing", "position"} in its file,
so readers know what is missing. Progress, and the error a run ends with, go to stdout. MAX_PAGES (of 100) caps
each listing, for a probe.
"""

import gzip
import http.client
import json
import os
import random
import sys
import time
import urllib.error
import urllib.request

API = "https://api.github.com"
OUT = "/workspace/out"


class GaveUp(RuntimeError):
    pass


def get(path, tries=10):
    for attempt in range(tries):
        req = urllib.request.Request(API + path, headers={"Accept": "application/vnd.github+json",
                                                          "User-Agent": "fp-github-prs"})
        try:
            with urllib.request.urlopen(req, timeout=120) as r:
                return json.load(r)
        except urllib.error.HTTPError as e:
            if e.code in (403, 429):
                reset = e.headers.get("X-RateLimit-Reset")
                limited = e.headers.get("X-RateLimit-Remaining") == "0"
                wait = int(reset) - time.time() + 10 if reset and limited else 60 * (attempt + 1)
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
    raise GaveUp(f"gave up on {path}")


def pages(path, max_pages):
    sep = "&" if "?" in path else "?"
    for page in range(1, (max_pages or 10**6) + 1):
        try:
            items = get(f"{path}{sep}per_page=100&page={page}", tries=4) or []
        except GaveUp:
            items = small_pages(path, sep, page)
        yield from items
        if len(items) < 100:
            return


def small_pages(path, sep, page):
    """Page `page` of 100 as ten pages of 10: GitHub times out on some pages of 100 (review
    comments with large diff hunks), and answers the same items in smaller pages."""
    print(json.dumps({"small_pages": path, "page": page}), flush=True)
    items = []
    for small in range((page - 1) * 10 + 1, page * 10 + 1):
        try:
            part = get(f"{path}{sep}per_page=10&page={small}", tries=4) or []
        except GaveUp:
            part = single_items(path, sep, small)
        items.extend(part)
        if len(part) < 10:
            break
    return items


def single_items(path, sep, small):
    """Page `small` of 10 one item at a time. An item GitHub keeps failing becomes a marker row,
    {"skipped": true, "listing", "position"} (its 1-based place in the listing), so a reader
    knows what is missing and the rest still comes."""
    items = []
    for position in range((small - 1) * 10 + 1, small * 10 + 1):
        try:
            one = get(f"{path}{sep}per_page=1&page={position}", tries=4) or []
        except GaveUp:
            print(json.dumps({"skipped": path, "position": position}), flush=True)
            one = [{"skipped": True, "listing": path, "position": position}]
        items.extend(one)
        if not one:
            break
    return items


def windows(path, max_pages):
    """Every item of a listing GitHub stops paging after some page (issues after 100, issue
    comments after 300; it answers 422): sorted by update time, read in windows, each starting
    where the last one's newest item was updated when GitHub refused a page (`since` includes
    that time, so ids already seen are skipped)."""
    seen, since = set(), None
    sep = "&" if "?" in path else "?"
    while True:
        window = f"{path}{sep}since={since}" if since else path
        newest, refused = since, False
        for page in range(1, (max_pages or 10**6) + 1):
            items = get(f"{window}&per_page=100&page={page}")
            if items is None:
                refused = True
                break
            for item in items:
                newest = item["updated_at"]
                if item["id"] not in seen:
                    seen.add(item["id"])
                    yield item
            if len(items) < 100:
                break
        if not refused or newest == since:
            return
        since = newest


def who(u):
    return {"login": (u or {}).get("login"), "bot": (u or {}).get("type") == "Bot"}


def number_of(url):
    return int(url.rsplit("/", 1)[-1]) if url else None


def write(path, rows):
    n = 0
    with gzip.open(path + ".part", "wt") as f:
        for row in rows:
            f.write(json.dumps(row) + "\n")
            n += 1
            if n % 5000 == 0:
                print(json.dumps({"progress": os.path.basename(path), "rows": n}), flush=True)
    os.rename(path + ".part", path)
    print(json.dumps({"wrote": path, "rows": n}), flush=True)


def collect(repo, reviews, max_pages, only, since=None):
    out = os.path.join(OUT, repo.replace("/", "__"))
    os.makedirs(out, exist_ok=True)
    numbers = []
    created = {}

    def prs():
        for p in pages(f"/repos/{repo}/pulls?state=all&sort=created&direction=asc", max_pages):
            if p.get("skipped"):
                yield p
                continue
            numbers.append(p["number"])
            created[p["number"]] = p["created_at"]
            yield {"number": p["number"], "title": p["title"], "body": p.get("body"),
                   "state": p["state"], "draft": p.get("draft"), "created": p["created_at"],
                   "closed": p["closed_at"], "merged_at": p["merged_at"],
                   "author": who(p["user"]), "author_association": p.get("author_association"),
                   "head_ref": p["head"]["ref"], "head": p["head"]["sha"],
                   "head_repo": (p["head"].get("repo") or {}).get("full_name"),
                   "base_ref": p["base"]["ref"], "base": p["base"]["sha"],
                   "merge_commit": p.get("merge_commit_sha"),
                   "labels": [l["name"] for l in p["labels"]]}

    def issues():
        for i in windows(f"/repos/{repo}/issues?state=all&sort=updated&direction=asc", max_pages):
            if i.get("skipped"):
                yield i
                continue
            if "pull_request" in i:
                continue
            yield {"number": i["number"], "title": i["title"], "body": i.get("body"),
                   "state": i["state"], "state_reason": i.get("state_reason"),
                   "created": i["created_at"], "closed": i["closed_at"], "author": who(i["user"]),
                   "labels": [l["name"] for l in i["labels"]]}

    def comments():
        for c in windows(f"/repos/{repo}/issues/comments?sort=updated&direction=asc", max_pages):
            if c.get("skipped"):
                yield c
                continue
            yield {"id": c["id"], "number": number_of(c.get("issue_url")), "author": who(c["user"]),
                   "author_association": c.get("author_association"),
                   "created": c["created_at"], "updated": c["updated_at"], "body": c.get("body")}

    def review_comments():
        for c in pages(f"/repos/{repo}/pulls/comments?sort=created&direction=asc", max_pages):
            if c.get("skipped"):
                yield c
                continue
            yield {"id": c["id"], "number": number_of(c.get("pull_request_url")),
                   "review_id": c.get("pull_request_review_id"),
                   "in_reply_to": c.get("in_reply_to_id"), "author": who(c["user"]),
                   "created": c["created_at"], "updated": c["updated_at"], "path": c.get("path"),
                   "line": c.get("line"), "original_line": c.get("original_line"),
                   "start_line": c.get("start_line"), "side": c.get("side"),
                   "commit": c.get("commit_id"), "original_commit": c.get("original_commit_id"),
                   "diff_hunk": c.get("diff_hunk"), "body": c.get("body")}

    def reviews_of(chosen):
        for i, n in enumerate(chosen, 1):
            for r in pages(f"/repos/{repo}/pulls/{n}/reviews", None):
                if r.get("skipped"):
                    yield r
                    continue
                yield {"number": n, "id": r["id"], "author": who(r["user"]), "state": r["state"],
                       "submitted": r.get("submitted_at"), "commit": r.get("commit_id"),
                       "body": r.get("body")}
            if i % 1000 == 0:
                print(json.dumps({"reviews_of": i, "of": len(chosen)}), flush=True)

    def wanted(name):
        return not only or name in only

    if wanted("prs") or (reviews and wanted("reviews")):
        rows = prs()
        if wanted("prs"):
            write(os.path.join(out, "prs.jsonl.gz"), rows)
        else:
            for _ in rows:
                pass
    if wanted("issues"):
        write(os.path.join(out, "issues.jsonl.gz"), issues())
    if wanted("comments"):
        write(os.path.join(out, "comments.jsonl.gz"), comments())
    if wanted("review_comments"):
        write(os.path.join(out, "review_comments.jsonl.gz"), review_comments())
    if reviews and wanted("reviews"):
        chosen = sorted(numbers)
        if since:
            chosen = [n for n in chosen if created[n] >= since]
        elif 0 < reviews < len(chosen):
            chosen = sorted(random.Random(20261211).sample(chosen, reviews))
        write(os.path.join(out, "reviews.jsonl.gz"), reviews_of(chosen))


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    reviews, max_pages, only, since = 0, None, set(), None
    for arg in sys.argv[2:]:
        if arg.startswith("only="):
            only = set(arg.split("=", 1)[1].split(","))
        elif arg == "reviews":
            reviews = -1
        elif arg.startswith("reviews_since="):
            reviews, since = -1, arg.split("=", 1)[1]
        elif arg.startswith("reviews="):
            reviews = int(arg.split("=", 1)[1])
        else:
            max_pages = int(arg)
    for line in open(sys.argv[1]):
        repo = line.split("#")[0].strip()
        if repo:
            collect(repo, reviews, max_pages, only, since)
            print(json.dumps({"done": repo}), flush=True)
    print(json.dumps({"end": True}), flush=True)


if __name__ == "__main__":
    try:
        main()
    except Exception:
        # wicket's log has the program's stdout: say why it failed there.
        import traceback
        print(json.dumps({"error": traceback.format_exc()}), flush=True)
        sys.exit(1)
