"""Archive the repository's GitHub traffic and send it to PostHog.

GitHub keeps views, clones, referrers and popular paths for 14 days only. This script merges each
fetch into an archive directory (the traffic-history branch) so the history is never lost, and sends
anything new to PostHog as events, where the site's own visits are already recorded.

Usage: repo_traffic.py ARCHIVE_DIR
Environment: GITHUB_REPOSITORY, GH_TOKEN (repository reads), TRAFFIC_TOKEN (Administration: read,
required by GitHub's traffic endpoints), POSTHOG_TOKEN and POSTHOG_HOST (optional; no events without them).
"""

import datetime as dt
import json
import os
import sys
import urllib.error
import urllib.request
from pathlib import Path

API = "https://api.github.com"


def get(path, token, accept="application/vnd.github+json"):
    request = urllib.request.Request(
        API + path,
        headers={"Accept": accept, "Authorization": f"Bearer {token}", "X-GitHub-Api-Version": "2022-11-28"},
    )
    with urllib.request.urlopen(request, timeout=30) as response:
        return json.load(response)


def get_all(path, token, accept="application/vnd.github+json"):
    items, page = [], 1
    while True:
        batch = get(f"{path}{'&' if '?' in path else '?'}per_page=100&page={page}", token, accept)
        items += batch
        if len(batch) < 100:
            return items
        page += 1


def load(path, default):
    return json.loads(path.read_text()) if path.exists() else default


def save(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=1, sort_keys=True) + "\n")


def main():
    archive = Path(sys.argv[1])
    repo = os.environ["GITHUB_REPOSITORY"]
    token = os.environ["GH_TOKEN"]
    traffic_token = os.environ.get("TRAFFIC_TOKEN", "")
    today = dt.datetime.now(dt.timezone.utc).date().isoformat()
    events = []
    sent = load(archive / "sent.json", {"traffic_through": "", "stars": [], "forks": []})

    def event(name, timestamp, **properties):
        events.append({
            "event": name,
            "distinct_id": f"github:{repo}",
            "timestamp": timestamp,
            "properties": {"$process_person_profile": False, "repository": repo, **properties},
        })

    # Daily views and clones. Today's numbers are still growing, so only finished days are sent.
    traffic = None
    if traffic_token:
        try:
            traffic = {kind: get(f"/repos/{repo}/traffic/{kind}", traffic_token) for kind in ("views", "clones")}
            popular = {kind: get(f"/repos/{repo}/traffic/popular/{kind}", traffic_token) for kind in ("referrers", "paths")}
        except urllib.error.HTTPError as error:
            print(f"::warning::GitHub refused the traffic endpoints ({error.code}). TRAFFIC_TOKEN needs Administration: read on {repo}.")
    else:
        print("::warning::TRAFFIC_TOKEN is not set, so views, clones and referrers are not archived.")

    if traffic:
        days = load(archive / "daily.json", {})
        for kind in ("views", "clones"):
            for day in traffic[kind][kind]:
                date = day["timestamp"][:10]
                days.setdefault(date, {})[kind] = {"count": day["count"], "uniques": day["uniques"]}
        save(archive / "daily.json", days)
        for date in sorted(days):
            if sent["traffic_through"] < date < today:
                views, clones = days[date].get("views", {}), days[date].get("clones", {})
                event("github_traffic_day", f"{date}T12:00:00Z",
                      views=views.get("count", 0), unique_visitors=views.get("uniques", 0),
                      clones=clones.get("count", 0), unique_cloners=clones.get("uniques", 0))
                sent["traffic_through"] = date
        save(archive / "popular" / f"{today}.json", popular)
        now = f"{today}T12:00:00Z"
        for row in popular["referrers"]:
            event("github_referrer_snapshot", now, referrer=row["referrer"], views=row["count"], unique_visitors=row["uniques"], window_days=14)
        for row in popular["paths"]:
            event("github_path_snapshot", now, path=row["path"], title=row["title"], views=row["count"], unique_visitors=row["uniques"], window_days=14)

    # Stars and forks carry their own dates, so every one becomes an event on the day it happened.
    for star in get_all(f"/repos/{repo}/stargazers", token, "application/vnd.github.star+json"):
        login = star["user"]["login"]
        if login not in sent["stars"]:
            event("github_star", star["starred_at"], user=login)
            sent["stars"].append(login)
    for fork in get_all(f"/repos/{repo}/forks?sort=oldest", token):
        name = fork["full_name"]
        if name not in sent["forks"]:
            event("github_fork", fork["created_at"], fork=name, owner=fork["owner"]["login"])
            sent["forks"].append(name)

    info = get(f"/repos/{repo}", token)
    releases = get_all(f"/repos/{repo}/releases", token)
    downloads = {release["tag_name"]: sum(asset["download_count"] for asset in release["assets"]) for release in releases}
    snapshot = {
        "date": today,
        "stars": info["stargazers_count"],
        "forks": info["forks_count"],
        "watchers": info["subscribers_count"],
        "open_issues_and_prs": info["open_issues_count"],
        "size_kib": info["size"],
        "release_downloads": downloads,
    }
    snapshots = archive / "snapshots.jsonl"
    lines = [line for line in snapshots.read_text().splitlines() if json.loads(line)["date"] != today] if snapshots.exists() else []
    snapshots.write_text("".join(line + "\n" for line in lines + [json.dumps(snapshot, sort_keys=True)]))
    event("github_repo_snapshot", f"{today}T12:00:00Z", **{k: v for k, v in snapshot.items() if k != "date"},
          total_release_downloads=sum(downloads.values()))
    for tag, count in downloads.items():
        event("github_release_downloads", f"{today}T12:00:00Z", release=tag, downloads=count)

    posthog_token = os.environ.get("POSTHOG_TOKEN", "")
    if not posthog_token:
        print("::warning::POSTHOG_TOKEN is not set, so nothing was sent to PostHog.")
    else:
        host = os.environ.get("POSTHOG_HOST", "https://us.i.posthog.com")
        for start in range(0, len(events), 500):
            body = json.dumps({"api_key": posthog_token, "batch": events[start:start + 500]}).encode()
            request = urllib.request.Request(f"{host}/batch/", data=body, headers={"Content-Type": "application/json"})
            urllib.request.urlopen(request, timeout=30).read()
        print(f"Sent {len(events)} events to PostHog.")
        # Recorded only after PostHog accepted the batch, so a failed send is retried on the next run.
        save(archive / "sent.json", sent)
    print(f"Archived traffic for {today}: {snapshot['stars']} stars, {snapshot['forks']} forks.")


if __name__ == "__main__":
    main()
